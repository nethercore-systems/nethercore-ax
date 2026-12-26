//! Fixed-address allocator; block sizes and free flags live in the copied heap.
use std::{
    alloc::{Layout, alloc_zeroed, dealloc},
    cell::{Cell, RefCell},
    ffi::c_void,
    mem::MaybeUninit,
    ptr,
    rc::{Rc, Weak},
};
const ALIGN: usize = 16;
#[repr(C)]
#[derive(Clone, Copy)]
struct Block {
    size: usize,
    free: usize,
}
const HEADER: usize = ALIGN; // Header and payload both start on a 16-byte boundary.
const _: () = assert!(size_of::<Block>() <= HEADER);

// The weak owner pins the instance identity without keeping a stopped VM alive.
// A live image is always independent, including when several frames are held.
pub(crate) struct Image {
    owner: Weak<Arena>,
    bytes: Vec<MaybeUninit<u8>>,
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
    live: usize,
    pub heap_peak_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusal: Option<Allocation>,
}

impl LoadHeap {
    /// Start the next measurement with the blocks still live after collection.
    pub(super) fn for_init(self) -> Self {
        Self {
            heap_peak_bytes: self.live,
            refusal: None,
            ..self
        }
    }
}

#[derive(Clone, Copy, serde::Serialize)]
pub(super) struct Allocation {
    pub used_bytes: usize,
    pub requested_bytes: usize,
}

pub(super) struct Arena {
    base: *mut u8,
    layout: Layout,
    pub(super) loading: Cell<Option<LoadHeap>>,
    pub(super) requested: Cell<u64>,
    pub(super) refused: Cell<bool>,
    spare_image: RefCell<Vec<MaybeUninit<u8>>>,
}
impl Arena {
    pub(super) fn new(capacity: usize) -> Self {
        assert!(capacity >= 2 * HEADER && capacity.is_multiple_of(ALIGN));
        let layout = Layout::from_size_align(capacity, ALIGN).unwrap();
        let base = unsafe { alloc_zeroed(layout) };
        if base.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        unsafe {
            ptr::write(
                base.cast::<Block>(),
                Block {
                    size: capacity,
                    free: 1,
                },
            );
        }
        Self {
            base,
            layout,
            loading: Cell::default(),
            requested: Cell::new(0),
            refused: Cell::new(false),
            spare_image: RefCell::default(),
        }
    }
    unsafe fn header(&self, offset: usize) -> Block {
        unsafe { ptr::read(self.base.add(offset).cast()) }
    }
    unsafe fn put(&self, offset: usize, block: Block) {
        unsafe {
            ptr::write(self.base.add(offset).cast(), block);
        }
    }
    unsafe fn allocate(&self, size: usize) -> *mut c_void {
        let Some(total) = size
            .checked_add(HEADER + ALIGN - 1)
            .map(|n| n & !(ALIGN - 1))
        else {
            return ptr::null_mut();
        };
        let mut offset = 0;
        while offset < self.layout.size() {
            let block = unsafe { self.header(offset) };
            if block.size < HEADER || block.size > self.layout.size() - offset {
                return ptr::null_mut();
            }
            if block.free != 0 && block.size >= total {
                let used = if block.size - total >= HEADER + ALIGN {
                    total
                } else {
                    block.size
                };
                if let Some(mut heap) = self.loading.get() {
                    heap.live += used;
                    heap.heap_peak_bytes = heap.heap_peak_bytes.max(heap.live);
                    self.loading.set(Some(heap));
                }
                unsafe {
                    self.put(
                        offset,
                        Block {
                            size: used,
                            free: 0,
                        },
                    );
                    if used < block.size {
                        self.put(
                            offset + used,
                            Block {
                                size: block.size - used,
                                free: 1,
                            },
                        );
                    }
                    return self.base.add(offset + HEADER).cast();
                }
            }
            offset += block.size;
        }
        ptr::null_mut()
    }
    unsafe fn release(&self, p: *mut c_void) {
        if p.is_null() {
            return;
        }
        let offset = p as usize - self.base as usize - HEADER;
        unsafe {
            let mut b = self.header(offset);
            if let Some(mut heap) = self.loading.get() {
                heap.live -= b.size;
                self.loading.set(Some(heap));
            }
            b.free = 1;
            self.put(offset, b);
        }
        let mut offset = 0;
        while offset < self.layout.size() {
            let mut block = unsafe { self.header(offset) };
            if block.size < HEADER || block.size > self.layout.size() - offset {
                return;
            }
            let next = offset + block.size;
            if next < self.layout.size() && block.free != 0 {
                let other = unsafe { self.header(next) };
                if other.free != 0 {
                    block.size += other.size;
                    unsafe {
                        self.put(offset, block);
                    }
                    continue;
                }
            }
            offset = next;
        }
    }
    // Preserve every allocation, interior hole and allocator header. Only the
    // final free block's payload is unused. Its header restores the full extent.
    fn checkpoint_len(&self) -> usize {
        let capacity = self.layout.size();
        let mut offset = 0;
        while offset < capacity {
            // The first header is permanent. Every block spans an integral
            // number of aligned units and includes its own header.
            let block = unsafe { self.header(offset) };
            let left = capacity - offset;
            if block.size == left && block.free == 1 {
                return offset + HEADER;
            }
            if block.size < HEADER || !block.size.is_multiple_of(ALIGN) || block.size >= left {
                break;
            }
            offset += block.size;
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
        if new <= unsafe { arena.header(offset) }.size - HEADER {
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
