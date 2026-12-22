//! One prepared libxmp-lite player. Only self-contained, structurally
//! admitted AX assets reach this boundary. No path, callback or device API.
use std::{
    ffi::{c_char, c_int, c_long, c_void},
    ptr::{self, NonNull},
};

unsafe extern "C" {
    fn ax_xmp_it_size(
        bytes: *const u8,
        size: c_long,
        frames: c_int,
        flags: c_int,
        convert: c_int,
    ) -> c_long;
    fn ax_xmp_open(
        bytes: *const u8,
        length: c_long,
        kind: *const c_char,
        budget: &mut usize,
        error: &mut c_int,
    ) -> *mut c_void;
    fn ax_xmp_seek(ctx: NonNull<c_void>, order: c_int) -> c_int;
    fn ax_xmp_frame(ctx: NonNull<c_void>, pcm: &mut *const i16, loops: &mut c_int) -> c_int;
    fn xmp_free_context(ctx: NonNull<c_void>);
}

/// Input and PCM blocks used during the compressed IT sample check.
pub const IT_SCRATCH: usize = (64 + 32) << 10;

/// Length actually consumed by libxmp, including each channel's block headers.
pub fn it_sample_size(data: &[u8], frames: usize, flags: u8, convert: u8) -> Option<usize> {
    // SAFETY: the decoder reads this borrowed slice synchronously. Scratch and
    // output are local to the adapter, sized for the largest IT block.
    let size = unsafe {
        ax_xmp_it_size(
            data.as_ptr(),
            data.len().try_into().ok()?,
            frames.try_into().ok()?,
            flags.into(),
            convert.into(),
        )
    };
    size.try_into().ok()
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Format,
    Decode,
    Memory,
}

pub struct Player {
    ctx: NonNull<c_void>,
    pcm: *const i16,
    left: usize,
    loops: c_int,
}

impl Player {
    /// The returned charge includes scratch freed during preparation. The
    /// native context owns all its sample data when this call returns.
    pub fn open(bytes: &[u8], kind: &str, mut budget: usize) -> Result<(Self, usize), Error> {
        let kind = match kind {
            "MOD" => c"Protracker",
            "S3M" => c"Scream Tracker 3",
            "XM" => c"Fast Tracker II",
            "IT" => c"Impulse Tracker",
            _ => return Err(Error::Format),
        };
        let len = bytes.len().try_into().map_err(|_| Error::Memory)?;
        let mut error = 0;
        // SAFETY: the slice and nul-terminated name live through this
        // synchronous, read-only memory load. The two outputs are distinct.
        let ctx =
            unsafe { ax_xmp_open(bytes.as_ptr(), len, kind.as_ptr(), &mut budget, &mut error) };
        let ctx = NonNull::new(ctx).ok_or(match error {
            1 => Error::Format,
            3 => Error::Memory,
            _ => Error::Decode,
        })?;
        Ok((
            Self {
                ctx,
                pcm: ptr::null(),
                left: 0,
                loops: 0,
            },
            budget,
        ))
    }

    pub fn seek(&mut self, order: u32) -> Result<(), Error> {
        self.left = 0;
        self.loops = 0;
        let order = order.try_into().map_err(|_| Error::Decode)?;
        // SAFETY: exclusive access to a live, started player.
        if unsafe { ax_xmp_seek(self.ctx, order) } == 0 {
            return Err(Error::Decode);
        }
        Ok(())
    }

    /// Consume at most one tracker tick. Keep unused stereo frames in the
    /// player's own buffer until the next pull, even across AX tick boundaries.
    pub fn read(&mut self, frames: usize, looping: bool) -> Result<(&[i16], bool), Error> {
        let mut wrapped = false;
        if self.left == 0 {
            let mut loops = 0;
            // SAFETY: no earlier borrow can survive a mutable call. The
            // adapter checks the native frame size and stereo sample format.
            let count = unsafe { ax_xmp_frame(self.ctx, &mut self.pcm, &mut loops) };
            if count < 0 {
                return Err(Error::Decode);
            }
            wrapped = loops != self.loops;
            if count == 0 || (wrapped && !looping) {
                return Ok((&[], false));
            }
            self.loops = loops;
            self.left = count as usize;
        }
        let count = self.left.min(frames);
        self.left -= count;
        // SAFETY: the 16-bit stereo buffer is live until seek, next frame
        // or drop. The mutable borrow excludes all three while in use.
        unsafe {
            let samples = std::slice::from_raw_parts(self.pcm, count * 2);
            self.pcm = self.pcm.add(count * 2);
            Ok((samples, wrapped))
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: this unique owner releases the player and its module once.
        unsafe { xmp_free_context(self.ctx) }
    }
}

#[test]
fn denied_player_start_releases_native_allocations() {
    unsafe extern "C" {
        fn ax_xmp_live_bytes() -> usize;
    }
    // SAFETY: read-only walk of this thread's outstanding native blocks.
    let live = || unsafe { ax_xmp_live_bytes() };
    for (kind, bytes) in [
        (
            "MOD",
            &include_bytes!("../../../tests/fixtures/trackers/lantern.mod")[..],
        ),
        (
            "S3M",
            &include_bytes!("../../../tests/fixtures/trackers/signal.s3m")[..],
        ),
        (
            "XM",
            &include_bytes!("../../../tests/fixtures/trackers/riverside.xm")[..],
        ),
        (
            "IT",
            &include_bytes!("../../../tests/fixtures/trackers/all-clear.it")[..],
        ),
    ] {
        let open = |limit| Player::open(bytes, kind, limit);
        assert_eq!(live(), 0);
        let (mut first, cost) = open(1 << 20).unwrap();
        let before = live();
        assert!(before > 0 && before <= cost);
        for limit in [0, cost / 4, cost / 2, cost * 3 / 4, cost - 1] {
            assert!(matches!(open(limit), Err(Error::Memory)));
            assert_eq!(live(), before, "after {kind} open with {limit} bytes");
        }
        let (mut second, _) = open(cost).unwrap();
        assert_eq!(live(), 2 * before);
        assert_eq!(first.read(400, false).unwrap().0.len(), 800);
        drop(first);
        assert_eq!(live(), before);
        assert_eq!(second.read(400, false).unwrap().0.len(), 800);
        drop(second);
        assert_eq!(live(), 0);
    }
}
