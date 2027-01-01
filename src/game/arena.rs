//! Fixed-address allocator; block sizes and links live in the copied heap.
use std::{
    alloc::{Layout, alloc_zeroed, dealloc},
    cell::{Cell, RefCell},
    ffi::c_void,
    mem::MaybeUninit,
    ptr,
    rc::{Rc, Weak},
};
const ALIGN: usize = 16;
const NONE: u32 = u32::MAX;
const USED: u32 = u32::MAX - 1;
#[repr(C)]
#[derive(Clone, Copy)]
struct Block {
    size: u32,
    prev: u32,
    prev_free: u32,
    next_free: u32,
}
const HEADER: usize = ALIGN; // Header and payload both start on a 16-byte boundary.
const _: () = assert!(size_of::<Block>() <= HEADER);

impl Block {
    fn free(self) -> bool {
        self.prev_free != USED
    }
}

// The weak owner pins the instance identity without keeping a stopped VM alive.
// A live image is always independent, including when several frames are held.
pub(crate) struct Image {
    owner: Weak<Arena>,
    bytes: Vec<MaybeUninit<u8>>,
    free_head: u32,
    free_tail: u32,
}

impl Image {
    pub(super) fn len(&self) -> usize {
        self.bytes.len()
    }

    pub(super) fn as_ptr(&self) -> *const MaybeUninit<u8> {
        self.bytes.as_ptr()
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        if let Some(arena) = self.owner.upgrade() {
            let mut spare = arena.spare_image.borrow_mut();
            if self.bytes.capacity() > spare.capacity() {
                *spare = std::mem::take(&mut self.bytes);
            }
        }
    }
}

// Observe only the loading interval. These counts never affect placement,
// survive into gameplay or need checkpoint/restore bookkeeping.
#[derive(Clone, Copy, Default, serde::Serialize)]
pub(super) struct LoadHeap {
    #[serde(skip)]
    pub(super) live: usize,
    pub heap_peak_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusal: Option<Allocation>,
}

#[derive(Clone, Copy, serde::Serialize)]
pub(super) struct Allocation {
    pub used_bytes: usize,
    pub requested_bytes: usize,
}

pub(super) struct Arena {
    base: *mut u8,
    layout: Layout,
    free_head: Cell<u32>,
    free_tail: Cell<u32>,
    pub(super) loading: Cell<Option<LoadHeap>>,
    pub(super) requested: Cell<u64>,
    pub(super) refused: Cell<bool>,
    spare_image: RefCell<Vec<MaybeUninit<u8>>>,
}
impl Arena {
    pub(super) fn new(capacity: usize) -> Self {
        assert!(capacity >= 2 * HEADER && capacity.is_multiple_of(ALIGN));
        let size = u32::try_from(capacity).expect("arena capacity exceeds u32");
        let layout = Layout::from_size_align(capacity, ALIGN).unwrap();
        let base = unsafe { alloc_zeroed(layout) };
        if base.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        unsafe {
            ptr::write(
                base.cast::<Block>(),
                Block {
                    size,
                    prev: NONE,
                    prev_free: NONE,
                    next_free: NONE,
                },
            );
        }
        Self {
            base,
            layout,
            free_head: Cell::new(0),
            free_tail: Cell::new(0),
            loading: Cell::default(),
            requested: Cell::new(0),
            refused: Cell::new(false),
            spare_image: RefCell::default(),
        }
    }
    // SAFETY: `offset` is an aligned header offset inside the arena.
    unsafe fn header(&self, offset: usize) -> Block {
        unsafe { ptr::read(self.base.add(offset).cast()) }
    }
    // SAFETY: `offset` is an aligned header offset inside the arena.
    unsafe fn put(&self, offset: usize, block: Block) {
        unsafe {
            ptr::write(self.base.add(offset).cast(), block);
        }
    }
    // SAFETY: `offset` is the aligned header of an initialized free block.
    unsafe fn set_next_free(&self, offset: u32, next_free: u32) {
        unsafe {
            (*self.base.add(offset as usize).cast::<Block>()).next_free = next_free;
        }
    }
    // SAFETY: `offset` is the aligned header of an initialized free block.
    unsafe fn set_prev_free(&self, offset: u32, prev_free: u32) {
        unsafe {
            (*self.base.add(offset as usize).cast::<Block>()).prev_free = prev_free;
        }
    }
    // SAFETY: `offset` is the aligned header of an initialized block.
    unsafe fn set_prev(&self, offset: u32, prev: u32) {
        unsafe {
            (*self.base.add(offset as usize).cast::<Block>()).prev = prev;
        }
    }
    fn valid_offset(&self, offset: u32) -> bool {
        let offset = offset as usize;
        offset.is_multiple_of(ALIGN) && offset <= self.layout.size() - HEADER
    }
    // Replace the range between `prev` and `next` with `node`; a node header
    // already carries these outside links. Only endpoints and neighbor links move.
    // SAFETY: `prev`/`next` are NONE or aligned free-list offsets and `node` is
    // NONE or an aligned free header already naming these links.
    unsafe fn splice(&self, prev: u32, node: Option<u32>, next: u32) {
        let linked = node.unwrap_or(next);
        if prev == NONE {
            self.free_head.set(linked);
        } else {
            unsafe { self.set_next_free(prev, linked) };
        }
        let linked = node.unwrap_or(prev);
        if next == NONE {
            self.free_tail.set(linked);
        } else {
            unsafe { self.set_prev_free(next, linked) };
        }
    }
    unsafe fn allocate(&self, size: usize) -> *mut c_void {
        let Some(total) = size
            .checked_add(HEADER + ALIGN - 1)
            .map(|n| n & !(ALIGN - 1))
        else {
            return ptr::null_mut();
        };
        let capacity = self.layout.size();
        if total > capacity {
            return ptr::null_mut();
        }
        let mut offset = self.free_head.get();
        while offset != NONE {
            if !self.valid_offset(offset) {
                return ptr::null_mut();
            }
            let off = offset as usize;
            let block = unsafe { self.header(off) };
            let bsize = block.size as usize;
            if !block.free()
                || bsize < HEADER
                || !bsize.is_multiple_of(ALIGN)
                || bsize > capacity - off
            {
                return ptr::null_mut();
            }
            if bsize >= total {
                let used = if bsize - total >= HEADER + ALIGN {
                    total
                } else {
                    bsize
                };
                if let Some(mut heap) = self.loading.get() {
                    heap.live += used;
                    heap.heap_peak_bytes = heap.heap_peak_bytes.max(heap.live);
                    self.loading.set(Some(heap));
                }
                let replacement = if used < bsize {
                    let rem = off + used;
                    let rem_offset = rem as u32;
                    unsafe {
                        self.put(
                            rem,
                            Block {
                                size: (bsize - used) as u32,
                                prev: offset,
                                prev_free: block.prev_free,
                                next_free: block.next_free,
                            },
                        );
                        if off + bsize < capacity {
                            self.set_prev((off + bsize) as u32, rem_offset);
                        }
                    }
                    Some(rem_offset)
                } else {
                    None
                };
                unsafe {
                    self.put(
                        off,
                        Block {
                            size: used as u32,
                            prev: block.prev,
                            prev_free: USED,
                            next_free: USED,
                        },
                    );
                    self.splice(block.prev_free, replacement, block.next_free);
                }
                return unsafe { self.base.add(off + HEADER).cast() };
            }
            let next = block.next_free;
            if next != NONE && (next <= offset || !self.valid_offset(next)) {
                return ptr::null_mut();
            }
            offset = next;
        }
        ptr::null_mut()
    }
    unsafe fn release(&self, p: *mut c_void) {
        if p.is_null() {
            return;
        }
        let capacity = self.layout.size();
        let Some(offset) = (p as usize)
            .checked_sub(self.base as usize)
            .and_then(|n| n.checked_sub(HEADER))
        else {
            return;
        };
        if offset >= capacity || !offset.is_multiple_of(ALIGN) {
            return;
        }
        let block = unsafe { self.header(offset) };
        let bsize = block.size as usize;
        if block.free()
            || bsize < HEADER
            || !bsize.is_multiple_of(ALIGN)
            || bsize > capacity - offset
        {
            return;
        }
        if let Some(mut heap) = self.loading.get() {
            heap.live -= bsize;
            self.loading.set(Some(heap));
        }
        let next = offset + bsize;
        let left = if block.prev == NONE {
            None
        } else if self.valid_offset(block.prev) {
            let lo = block.prev as usize;
            let lb = unsafe { self.header(lo) };
            let ls = lb.size as usize;
            (lo < offset
                && lb.free()
                && ls >= HEADER
                && ls.is_multiple_of(ALIGN)
                && offset - lo == ls)
                .then_some((block.prev, lb))
        } else {
            None
        };
        let right = if next < capacity {
            let ro = next as u32;
            let rb = unsafe { self.header(next) };
            let rs = rb.size as usize;
            (rb.free() && rs >= HEADER && rs.is_multiple_of(ALIGN) && rs <= capacity - next)
                .then_some((ro, rb))
        } else {
            None
        };
        let (prev_free, next_free) = if let Some((_, lb)) = left {
            (
                lb.prev_free,
                right.map_or(lb.next_free, |(_, rb)| rb.next_free),
            )
        } else if let Some((_, rb)) = right {
            (rb.prev_free, rb.next_free)
        } else {
            let mut prev_free = NONE;
            let mut cur = self.free_head.get();
            while cur != NONE {
                if !self.valid_offset(cur) {
                    return;
                }
                if cur as usize > offset {
                    break;
                }
                if cur as usize == offset || (prev_free != NONE && cur <= prev_free) {
                    return;
                }
                let cb = unsafe { self.header(cur as usize) };
                if !cb.free() {
                    return;
                }
                let next_free = cb.next_free;
                if next_free != NONE && (next_free <= cur || !self.valid_offset(next_free)) {
                    return;
                }
                prev_free = cur;
                cur = next_free;
            }
            (prev_free, cur)
        };
        let merged = bsize
            + left.map_or(0, |(_, lb)| lb.size as usize)
            + right.map_or(0, |(_, rb)| rb.size as usize);
        let start = left.map_or(offset, |(lo, _)| lo as usize);
        let prev = left.map_or(block.prev, |(_, lb)| lb.prev);
        let end = start + merged;
        unsafe {
            self.put(
                start,
                Block {
                    size: merged as u32,
                    prev,
                    prev_free,
                    next_free,
                },
            );
            self.splice(prev_free, Some(start as u32), next_free);
            if (left.is_some() || right.is_some()) && end < capacity {
                self.set_prev(end as u32, start as u32);
            }
        }
    }
    // Preserve every allocation, interior hole and allocator header. Only the
    // final free block's payload is unused. Its header restores the full extent.
    fn checkpoint_len(&self) -> usize {
        let capacity = self.layout.size();
        let tail = self.free_tail.get();
        if !self.valid_offset(tail) {
            return capacity;
        }
        let offset = tail as usize;
        let block = unsafe { self.header(offset) };
        let size = block.size as usize;
        if block.free() && size >= HEADER && size.is_multiple_of(ALIGN) && size == capacity - offset
        {
            return offset + HEADER;
        }
        capacity
    }

    pub(super) fn snapshot(self: &Rc<Self>, include_free_tail: bool) -> Image {
        let capacity = self.layout.size();
        let len = if include_free_tail {
            capacity
        } else {
            self.checkpoint_len()
        };
        let source =
            unsafe { std::slice::from_raw_parts(self.base.cast::<MaybeUninit<u8>>(), len) };
        let mut bytes = self.spare_image.take();
        if bytes.capacity() < len {
            bytes = Vec::with_capacity(len.next_power_of_two().min(capacity));
        }
        bytes.clear();
        bytes.extend_from_slice(source);
        Image {
            owner: Rc::downgrade(self),
            bytes,
            free_head: self.free_head.get(),
            free_tail: self.free_tail.get(),
        }
    }

    #[must_use]
    pub(super) fn restore(&self, image: &Image) -> bool {
        if !ptr::eq(self, image.owner.as_ptr()) {
            return false;
        }
        // Only the saved state determines the copy extent. The live VM may
        // have coalesced or split arbitrary blocks since this image was taken.
        unsafe {
            ptr::copy_nonoverlapping(image.as_ptr(), self.base.cast(), image.len());
        }
        self.free_head.set(image.free_head);
        self.free_tail.set(image.free_tail);
        true
    }
}
impl Drop for Arena {
    fn drop(&mut self) {
        unsafe {
            dealloc(self.base, self.layout);
        }
    }
}

#[cfg(test)]
fn payload_offset(arena: &Arena, p: *mut c_void) -> usize {
    assert!(!p.is_null());
    p as usize - arena.base as usize - HEADER
}

#[test]
fn arena_exact_fit_after_restore() {
    // One live byte costs an aligned block. The next allocation must also
    // fit its header; restoring must recover precisely that free extent.
    let capacity = 8 << 20;
    let arena = Rc::new(Arena::new(capacity));
    let fit = capacity - 2 * HEADER - ALIGN;
    // No guest or aliases; probes never dereference or retain a freed pointer.
    assert!(!unsafe { arena.allocate(1) }.is_null());
    let image = arena.snapshot(false);
    assert_eq!(image.len(), 2 * HEADER + ALIGN);
    for bytes in [fit - 1, fit, fit + 1, fit] {
        let refused = unsafe { arena.allocate(bytes).is_null() };
        assert_eq!(refused, bytes > fit);
        assert!(arena.restore(&image));
    }
}

#[test]
fn restores_independent_images_across_holes_and_growth() {
    let arena = Rc::new(Arena::new(256));
    let empty = arena.snapshot(false);
    assert_eq!(empty.len(), HEADER);
    // No guest. Access only initialized marker bytes in the restored live blocks.
    unsafe {
        let first = arena.allocate(1);
        let second = arena.allocate(1).cast::<u8>();
        assert!(!first.is_null() && !second.is_null());
        second.write(42);
        arena.release(first);
        let hole = arena.snapshot(false);
        assert_eq!(hole.len(), 2 * (HEADER + ALIGN) + HEADER);

        let end = arena.allocate(256 - hole.len()).cast::<u8>();
        assert!(!end.is_null());
        end.write(7);
        second.write(11);
        let full = arena.snapshot(false);
        assert_eq!(full.len(), 256);

        assert!(arena.restore(&empty));
        assert!(!arena.allocate(256 - HEADER).is_null());
        assert!(arena.restore(&hole));
        assert_eq!(second.read(), 42);
        assert_eq!(arena.allocate(1), first);
        assert_eq!(arena.allocate(32), end.cast());
        end.write(0);

        assert!(arena.restore(&full));
        assert_eq!((second.read(), end.read()), (11, 7));
        assert!(arena.allocate(ALIGN + 1).is_null());
        drop(full);
        assert!(arena.restore(&empty));
        assert_eq!(arena.snapshot(false).len(), HEADER);
        assert_eq!(arena.snapshot(true).len(), 256);
    }
    assert!(!Arena::new(256).restore(&empty));
}

#[test]
fn splits_only_when_the_remainder_fits_a_header_and_alignment() {
    let arena = Rc::new(Arena::new(64));
    unsafe {
        let first = arena.allocate(16);
        assert_eq!(payload_offset(&arena, first), 0);
        // A 32-byte remainder is the minimum split and stays free.
        let second = arena.allocate(1);
        assert_eq!(payload_offset(&arena, second), 32);
        assert!(arena.allocate(1).is_null());
    }
    let arena = Rc::new(Arena::new(48));
    unsafe {
        let only = arena.allocate(16);
        assert_eq!(payload_offset(&arena, only), 0);
        // A 16-byte remainder is absorbed into the allocated block.
        assert_eq!(arena.header(0).size, 48);
        assert!(arena.allocate(1).is_null());
    }
}

#[test]
fn coalesces_free_neighbors_before_first_fit() {
    let check =
        |capacity: usize, blocks: usize, releases: &[usize], payload: usize, start: usize| unsafe {
            let arena = Rc::new(Arena::new(capacity));
            let mut pointers = [ptr::null_mut(); 3];
            for pointer in &mut pointers[..blocks] {
                *pointer = arena.allocate(1);
            }
            for &block in releases {
                arena.release(pointers[block]);
            }
            let merged = arena.allocate(payload);
            assert_eq!(payload_offset(&arena, merged), start);
            assert!(arena.allocate(1).is_null());
        };
    check(64, 2, &[0, 1], 40, 0); // left neighbor only
    check(96, 2, &[1], 40, 32); // right neighbor only, merging the free tail
    check(96, 3, &[0, 2, 1], 60, 0); // both neighbors
}

#[test]
fn fragmentation_refuses_then_recovers_and_keeps_first_fit() {
    let arena = Rc::new(Arena::new(128));
    unsafe {
        let a = arena.allocate(1);
        let b = arena.allocate(1);
        let c = arena.allocate(1);
        let d = arena.allocate(1);
        assert_eq!(
            [a, b, c, d].map(|p| payload_offset(&arena, p)),
            [0, 32, 64, 96]
        );
        arena.release(a);
        arena.release(c);
        // Two 32-byte holes cannot hold a 48-byte aligned request.
        assert!(arena.allocate(17).is_null());
        let small = arena.allocate(1);
        assert_eq!(payload_offset(&arena, small), 0);
        // Releasing the separator joins the remaining hole to the right.
        arena.release(b);
        let merged = arena.allocate(17);
        assert_eq!(payload_offset(&arena, merged), 32);
        assert!(arena.allocate(1).is_null());
    }
}

#[test]
fn restores_out_of_order_holes_after_other_images() {
    let arena = Rc::new(Arena::new(256));
    unsafe {
        let a = arena.allocate(1);
        let b = arena.allocate(1);
        let c = arena.allocate(1);
        let d = arena.allocate(1);
        assert!(!a.is_null() && !b.is_null() && !c.is_null() && !d.is_null());
        // Free the higher hole first so restoration must rebuild address order.
        arena.release(c);
        arena.release(a);
        let saved = arena.snapshot(false);
        assert_eq!(saved.len(), 128 + HEADER);

        // Coalesce the first three blocks and consume the tail: different endpoints.
        arena.release(b);
        let big = arena.allocate(100);
        assert_eq!(payload_offset(&arena, big), 128);
        let other = arena.snapshot(false);
        assert_eq!(other.len(), 256);

        assert!(arena.restore(&saved));
        assert_eq!(arena.snapshot(false).len(), saved.len());
        let split = arena.allocate(40);
        assert_eq!(payload_offset(&arena, split), 128);

        assert!(arena.restore(&other));
        let first = arena.allocate(48);
        assert_eq!(payload_offset(&arena, first), 0);

        assert!(arena.restore(&saved));
        let tail = arena.allocate(48);
        assert_eq!(payload_offset(&arena, tail), 128);
    }
}

#[test]
fn load_accounting_matches_realloc_and_block_sizes() {
    let arena = Rc::new(Arena::new(256));
    arena.loading.set(Some(LoadHeap::default()));
    let heap = || arena.loading.get().expect("load heap");
    unsafe {
        let ud = Rc::as_ptr(&arena).cast_mut().cast::<c_void>();
        let first = allocator(ud, ptr::null_mut(), 0, 17);
        assert_eq!(payload_offset(&arena, first), 0);
        assert_eq!((heap().live, heap().heap_peak_bytes), (48, 48));
        assert_eq!(arena.requested.get(), 17);

        let same = allocator(ud, first, 17, 24);
        assert_eq!(same, first);
        assert_eq!((heap().live, heap().heap_peak_bytes), (48, 48));
        assert_eq!(arena.requested.get(), 24);

        first.cast::<u8>().write_bytes(0xA5, 24);
        let grown = allocator(ud, first, 24, 40);
        assert_ne!(grown, first);
        assert_eq!(payload_offset(&arena, grown), 48);
        assert_eq!((heap().live, heap().heap_peak_bytes), (64, 112));
        assert_eq!(arena.requested.get(), 40);
        assert!(
            std::slice::from_raw_parts(grown.cast::<u8>(), 24)
                .iter()
                .all(|&byte| byte == 0xA5)
        );

        let shrunk = allocator(ud, grown, 40, 20);
        assert_eq!(shrunk, grown);
        assert_eq!((heap().live, heap().heap_peak_bytes), (64, 112));
        assert_eq!(arena.requested.get(), 40);

        let failed = allocator(ud, grown, 20, 300);
        assert!(failed.is_null());
        assert!(arena.refused.get());
        let refusal = heap().refusal.expect("refusal recorded");
        assert_eq!((refusal.used_bytes, refusal.requested_bytes), (64, 300));
        assert_eq!((heap().live, heap().heap_peak_bytes), (64, 112));
        assert_eq!(arena.requested.get(), 320);

        assert!(allocator(ud, grown, 20, 0).is_null());
        assert_eq!((heap().live, heap().heap_peak_bytes), (0, 112));
        let recovered = allocator(ud, ptr::null_mut(), 0, 16);
        assert_eq!(payload_offset(&arena, recovered), 0);
        assert_eq!((heap().live, heap().heap_peak_bytes), (32, 112));
        assert_eq!(arena.requested.get(), 336);
    }
}

pub(super) unsafe extern "C" fn allocator(
    ud: *mut c_void,
    p: *mut c_void,
    old: usize,
    new: usize,
) -> *mut c_void {
    let arena = unsafe { &*ud.cast::<Arena>() };
    if new == 0 {
        unsafe { arena.release(p) };
        return ptr::null_mut();
    }
    arena
        .requested
        .set(arena.requested.get() + new.saturating_sub(if p.is_null() { 0 } else { old }) as u64);
    if !p.is_null() {
        let offset = p as usize - arena.base as usize - HEADER;
        if (unsafe { arena.header(offset) }.size as usize)
            .checked_sub(HEADER)
            .is_some_and(|payload| new <= payload)
        {
            return p;
        }
    }
    let replacement = unsafe { arena.allocate(new) };
    if replacement.is_null() {
        arena.refused.set(true);
        if let Some(mut heap) = arena.loading.get() {
            heap.refusal = Some(Allocation {
                used_bytes: heap.live,
                requested_bytes: new,
            });
            arena.loading.set(Some(heap));
        }
    } else if !p.is_null() {
        unsafe {
            ptr::copy_nonoverlapping(p.cast::<u8>(), replacement.cast::<u8>(), old.min(new));
            arena.release(p);
        }
    }
    replacement
}
