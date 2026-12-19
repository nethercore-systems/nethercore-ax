//! Fixed-address allocator; block sizes and free flags live in the copied heap.
use std::{
    alloc::{Layout, alloc_zeroed, dealloc},
    cell::{Cell, RefCell},
    ffi::c_void,
    mem::MaybeUninit,
    ptr,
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

pub(super) struct Arena {
    base: *mut u8,
    layout: Layout,
    pub(super) requested: Cell<u64>,
    pub(super) refused: Cell<bool>,
    spare_image: RefCell<Option<Box<[MaybeUninit<u8>]>>>,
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
            requested: Cell::new(0),
            refused: Cell::new(false),
            spare_image: RefCell::new(None),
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
    // Embedded pointers remain valid only in the originating VM, never across peers.
    pub(super) fn snapshot(&self) -> Box<[MaybeUninit<u8>]> {
        let source = unsafe {
            std::slice::from_raw_parts(self.base.cast::<MaybeUninit<u8>>(), self.layout.size())
        };
        if let Some(mut spare) = self.spare_image.borrow_mut().take() {
            spare.copy_from_slice(source);
            return spare;
        }
        source.into()
    }
    pub(super) fn recycle_image(&self, image: &mut Box<[MaybeUninit<u8>]>) {
        let mut spare = self.spare_image.borrow_mut();
        if spare.is_none() {
            *spare = Some(std::mem::take(image));
        }
    }
    pub(super) fn restore(&self, bytes: &[MaybeUninit<u8>]) {
        assert_eq!(bytes.len(), self.layout.size());
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), self.base.cast(), self.layout.size());
        }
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
    let capacity = 4 << 20;
    let arena = Arena::new(capacity);
    let fit = capacity - 2 * HEADER - ALIGN;
    // No guest or aliases; probes never dereference or retain a freed pointer.
    assert!(!unsafe { arena.allocate(1) }.is_null());
    let image = arena.snapshot();
    for bytes in [fit - 1, fit, fit + 1, fit] {
        let refused = unsafe { arena.allocate(bytes).is_null() };
        assert_eq!(refused, bytes > fit);
        arena.restore(&image);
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
        if new <= unsafe { arena.header(offset) }.size - HEADER {
            return p;
        }
    }
    let replacement = unsafe { arena.allocate(new) };
    if replacement.is_null() {
        arena.refused.set(true);
    } else if !p.is_null() {
        unsafe {
            ptr::copy_nonoverlapping(p.cast::<u8>(), replacement.cast::<u8>(), old.min(new));
            arena.release(p);
        }
    }
    replacement
}
