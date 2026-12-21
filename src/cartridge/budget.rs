//! Host reservations, not an allocator. Reserve before decode, native work or upload.
//! Keep the guard with the allocation; share that owner, not a second charge per ID.
//! Stored packages have their own host ledger. VM memory and rollback history stay separate.

use std::{
    cell::Cell,
    ops::{Deref, DerefMut},
    rc::Rc,
    sync::{Arc, Mutex},
};

pub(super) const RESIDENT_BYTES: usize = 256 << 20;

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

/// One room can keep its last playable package while offering a replacement.
/// The same allocation travels between the UI and worker, even on cancellation.
#[derive(Clone, Default)]
pub struct Packages(Arc<Mutex<Usage>>);

pub struct Package {
    bytes: Vec<u8>,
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

    pub fn allocate(&self, size: usize) -> Option<Package> {
        let mut usage = self.0.lock().unwrap();
        if size > super::MAX_PACKAGED_BYTES || size > 2 * super::MAX_PACKAGED_BYTES - usage.live {
            return None;
        }
        usage.live += size;
        usage.peak = usage.peak.max(usage.live);
        drop(usage);
        let mut package = Package {
            bytes: Vec::new(),
            _hold: PackageCharge {
                ledger: self.0.clone(),
                size,
            },
        };
        package.bytes.try_reserve_exact(size).ok()?;
        package.bytes.resize(size, 0);
        Some(package)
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

impl DerefMut for Package {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }
}

/// One set per host admission domain, including overlapping installations.
pub struct Budgets {
    resident: Rc<Cell<Usage>>,
    temporary: Rc<Cell<Usage>>,
    planned_graphics: Rc<Cell<Usage>>,
    display: Cell<Usage>,
    temporary_limit: usize,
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
        }
    }

    fn ledger(&self, pool: Pool) -> (&Cell<Usage>, usize) {
        // Independent provisional machine targets, not a shared allowance.
        match pool {
            Pool::Resident => (&self.resident, RESIDENT_BYTES),
            Pool::Temporary => (&self.temporary, self.temporary_limit),
            Pool::PlannedGraphics => (&self.planned_graphics, 256 << 20),
            Pool::Display => (&self.display, usize::MAX),
        }
    }

    /// Live and high-water bytes since construction, including failed candidates.
    pub fn usage(&self, pool: Pool) -> Usage {
        self.ledger(pool).0.get()
    }

    pub fn remaining(&self, pool: Pool) -> usize {
        let (ledger, limit) = self.ledger(pool);
        limit - ledger.get().live
    }

    fn charge(&self, pool: Pool, bytes: usize) -> Result<(), Pool> {
        if bytes > self.remaining(pool) {
            return Err(pool);
        }
        let (ledger, _) = self.ledger(pool);
        let mut usage = ledger.get();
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
        self.charge(Pool::Temporary, bytes)?;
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
