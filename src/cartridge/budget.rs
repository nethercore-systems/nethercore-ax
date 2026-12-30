//! Host reservations, not an allocator. Reserve before decode, native work or upload.
//! Keep the guard with the allocation; share that owner, not a second charge per ID.
//! Stored packages have their own host ledger. VM memory and rollback history stay separate.

use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    io,
    ops::Deref,
    rc::Rc,
    sync::{Arc, Mutex},
};

pub(super) const READER_TEMPORARY: usize = 32 << 20;
pub(super) const RESIDENT_BYTES: usize = 512 << 20;
pub(super) const PLANNED_GRAPHICS_BYTES: usize = 512 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pool {
    Resident,
    Temporary,
    /// Estimated upload destination bytes, not measured device memory.
    PlannedGraphics,
    /// Host display estimates, including target-sized staging. Device limits
    /// and fallible allocation govern these bytes independently of the game.
    Display,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub live: usize,
    pub peak: usize,
}

/// A room can offer a replacement and Workshop can stage an imported ROM.
/// The same allocation travels between the UI and worker, even on cancellation.
#[derive(Clone, Default)]
pub struct Packages(Arc<Mutex<Usage>>);

pub struct Package {
    bytes: Vec<u8>,
    digest: [u8; 32],
    _hold: PackageCharge,
}

struct PackageCharge {
    ledger: Arc<Mutex<Usage>>,
    size: usize,
}

impl Packages {
    pub fn usage(&self) -> Usage {
        *self.0.lock().unwrap()
    }

    /// Reserve before reading. A completed package is immutable, so admission and
    /// subsequent offers can use its digest without reading the contents again.
    /// A missing package means the reservation or allocation did not fit.
    pub fn read(&self, mut reader: impl io::Read, size: usize) -> io::Result<Option<Package>> {
        let mut usage = self.0.lock().unwrap();
        if size > super::MAX_PACKAGED_BYTES || size > 2 * super::MAX_PACKAGED_BYTES - usage.live {
            return Ok(None);
        }
        usage.live += size;
        usage.peak = usage.peak.max(usage.live);
        drop(usage);

        let hold = PackageCharge {
            ledger: self.0.clone(),
            size,
        };
        let mut bytes = Vec::new();
        if bytes.try_reserve_exact(size).is_err() {
            return Ok(None);
        }
        bytes.resize(size, 0);
        reader.read_exact(&mut bytes)?;
        let digest = Sha256::digest(&bytes).into();
        Ok(Some(Package {
            bytes,
            digest,
            _hold: hold,
        }))
    }
}

impl Package {
    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }
}

impl Drop for PackageCharge {
    fn drop(&mut self) {
        self.ledger.lock().unwrap().live -= self.size;
    }
}

impl Deref for Package {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}

#[test]
fn only_complete_packages_keep_their_charge() {
    let storage = Packages::default();
    let error = storage.read(&b"ab"[..], 3).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    assert_eq!(storage.usage().live, 0);

    let mut stream = &b"abcX"[..];
    let package = storage.read(&mut stream, 3).unwrap().unwrap();
    assert_eq!(stream, b"X");
    assert_eq!(&*package, b"abc");
    assert_eq!(package.digest()[..], Sha256::digest(b"abc")[..]);
    assert_eq!(storage.usage(), Usage { live: 3, peak: 3 });
}

/// One set per host admission domain, including overlapping installations.
pub struct Budgets {
    resident: Rc<Cell<Usage>>,
    temporary: Rc<Cell<Usage>>,
    planned_graphics: Rc<Cell<Usage>>,
    display: Cell<Usage>,
    temporary_limit: usize,
    launch_limit: usize,
}

impl Budgets {
    /// The host supplies a temporary byte bound; AX has no fixed target for it.
    pub fn new(temporary_limit: usize) -> Self {
        Self {
            resident: Rc::default(),
            temporary: Rc::default(),
            planned_graphics: Rc::default(),
            display: Cell::default(),
            temporary_limit,
            launch_limit: temporary_limit,
        }
    }

    /// Console keeps its usual host scratch bound outside Texture startup.
    /// Both uses share the same ledger, including any live host reservations.
    pub fn console() -> Self {
        Self {
            launch_limit: super::generation::LAUNCH_TEMPORARY,
            ..Self::new(READER_TEMPORARY)
        }
    }

    fn ledger(&self, pool: Pool) -> (&Cell<Usage>, usize) {
        // Independent provisional machine targets, not a shared allowance.
        match pool {
            Pool::Resident => (&self.resident, RESIDENT_BYTES),
            Pool::Temporary => (&self.temporary, self.temporary_limit),
            Pool::PlannedGraphics => (&self.planned_graphics, PLANNED_GRAPHICS_BYTES),
            Pool::Display => (&self.display, usize::MAX),
        }
    }

    /// Live and high-water bytes since construction, including failed candidates.
    pub fn usage(&self, pool: Pool) -> Usage {
        self.ledger(pool).0.get()
    }

    pub fn remaining(&self, pool: Pool) -> usize {
        let (ledger, limit) = self.ledger(pool);
        limit.saturating_sub(ledger.get().live)
    }

    fn charge(&self, pool: Pool, bytes: usize) -> Result<(), Pool> {
        let (ledger, limit) = self.ledger(pool);
        Self::charge_up_to(ledger, limit, bytes).map_err(|_| pool)
    }

    fn charge_up_to(ledger: &Cell<Usage>, limit: usize, bytes: usize) -> Result<(), usize> {
        let mut usage = ledger.get();
        if bytes > limit.saturating_sub(usage.live) {
            return Err(limit);
        }
        usage.live += bytes;
        usage.peak = usage.peak.max(usage.live);
        ledger.set(usage);
        Ok(())
    }

    pub fn reserve(&self, pool: Pool, bytes: usize) -> Result<Reservation<'_>, Pool> {
        self.charge(pool, bytes)?;
        Ok(Charge {
            ledger: self.ledger(pool).0,
            bytes,
        })
    }

    // Pending output can outlive presentation, including recording finalization.
    pub fn hold_temporary(&self, bytes: usize) -> Result<OwnedReservation, Pool> {
        self.hold_scratch(bytes, self.temporary_limit)
            .map_err(|_| Pool::Temporary)
    }

    pub(super) fn hold_launch(&self, bytes: usize) -> Result<OwnedReservation, usize> {
        self.hold_scratch(bytes, self.launch_limit)
    }

    fn hold_scratch(&self, bytes: usize, limit: usize) -> Result<OwnedReservation, usize> {
        Self::charge_up_to(&self.temporary, limit, bytes)?;
        Ok(Charge {
            ledger: self.temporary.clone(),
            bytes,
        })
    }

    // A recording grows one camera at a time, then releases unused capacity.
    pub(crate) fn extend_temporary(
        &self,
        charge: &mut OwnedReservation,
        bytes: usize,
    ) -> Result<(), Pool> {
        assert!(Rc::ptr_eq(&self.temporary, &charge.ledger));
        self.charge(Pool::Temporary, bytes)?;
        charge.bytes += bytes;
        Ok(())
    }

    pub(super) fn hold_graphics(&self, bytes: usize) -> Result<OwnedReservation, Pool> {
        self.charge(Pool::PlannedGraphics, bytes)?;
        Ok(Charge {
            ledger: self.planned_graphics.clone(),
            bytes,
        })
    }

    // The Game can retain immutable model bytes after its cartridge is unloaded.
    pub(super) fn hold_resident(&self, bytes: usize) -> Result<OwnedReservation, Pool> {
        self.charge(Pool::Resident, bytes)?;
        Ok(Charge {
            ledger: self.resident.clone(),
            bytes,
        })
    }
}

#[must_use = "dropping the reservation releases its bytes"]
pub struct Charge<L: Deref<Target = Cell<Usage>>> {
    ledger: L,
    bytes: usize,
}

pub type Reservation<'a> = Charge<&'a Cell<Usage>>;
pub type OwnedReservation = Charge<Rc<Cell<Usage>>>;

impl OwnedReservation {
    // Move ownership without a gap or a transient double charge.
    pub(super) fn absorb(&mut self, mut other: Self) {
        assert!(Rc::ptr_eq(&self.ledger, &other.ledger));
        self.bytes += other.bytes;
        other.bytes = 0;
    }
}

impl<L: Deref<Target = Cell<Usage>>> Charge<L> {
    /// Release unused headroom once the payload can no longer grow.
    pub fn shrink_to(&mut self, bytes: usize) {
        assert!(bytes <= self.bytes);
        let mut usage = self.ledger.get();
        usage.live -= self.bytes - bytes;
        self.ledger.set(usage);
        self.bytes = bytes;
    }
}

impl<L: Deref<Target = Cell<Usage>>> Drop for Charge<L> {
    fn drop(&mut self) {
        self.shrink_to(0);
    }
}

/// The installed value owns its reservations. Build privately against the same
/// budgets so the old installation remains charged and usable until success.
pub struct CartridgeSlot<'a, T> {
    budgets: &'a Budgets,
    installed: Option<T>,
}

impl<'a, T> CartridgeSlot<'a, T> {
    pub fn new(budgets: &'a Budgets) -> Self {
        Self {
            budgets,
            installed: None,
        }
    }

    pub fn installed(&self) -> Option<&T> {
        self.installed.as_ref()
    }

    pub fn replace<E>(&mut self, build: impl FnOnce(&'a Budgets) -> Result<T, E>) -> Result<(), E> {
        self.installed = Some(build(self.budgets)?);
        Ok(())
    }

    pub(super) fn take(&mut self) -> Option<T> {
        self.installed.take()
    }

    pub fn unload(&mut self) {
        self.installed = None;
    }
}
