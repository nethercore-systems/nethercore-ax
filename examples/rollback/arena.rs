//! Fixed-address allocator; block sizes and free flags live in the copied heap.
use std::{
    alloc::{Layout, alloc_zeroed, dealloc},
    ffi::c_void,
    mem::MaybeUninit,
    ptr,
};
const ALIGN: usize = 16;
// ponytail: whole fixed arena copies; page diffs only if snapshot bandwidth matters.
pub(super) const CAPACITY: usize = 2 * 1024 * 1024;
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
}
impl Arena {
    pub(super) fn new() -> Self {
        let layout = Layout::from_size_align(CAPACITY, ALIGN).unwrap();
        let base = unsafe { alloc_zeroed(layout) };
        if base.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        unsafe {
            ptr::write(
                base.cast::<Block>(),
                Block {
                    size: CAPACITY,
                    free: 1,
                },
            );
        }
        Self { base, layout }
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
        while offset < CAPACITY {
            let block = unsafe { self.header(offset) };
            if block.size < HEADER || block.size > CAPACITY - offset {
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
        while offset < CAPACITY {
            let mut block = unsafe { self.header(offset) };
            if block.size < HEADER || block.size > CAPACITY - offset {
                return;
            }
            let next = offset + block.size;
            if next < CAPACITY && block.free != 0 {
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
        unsafe { std::slice::from_raw_parts(self.base.cast::<MaybeUninit<u8>>(), CAPACITY).into() }
    }
    pub(super) fn restore(&self, bytes: &[MaybeUninit<u8>]) {
        assert_eq!(bytes.len(), CAPACITY);
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), self.base.cast(), CAPACITY);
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
    if p.is_null() {
        return unsafe { arena.allocate(new) };
    }
    let offset = p as usize - arena.base as usize - HEADER;
    if new <= unsafe { arena.header(offset) }.size - HEADER {
        return p;
    }
    let replacement = unsafe { arena.allocate(new) };
    if !replacement.is_null() {
        unsafe {
            ptr::copy_nonoverlapping(p.cast::<u8>(), replacement.cast::<u8>(), old.min(new));
            arena.release(p);
        }
    }
    replacement
}
