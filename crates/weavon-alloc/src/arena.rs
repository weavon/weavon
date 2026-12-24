//! The memory arena of a process that converts one document and then ends.
//!
//! The arena is one region of address space, and [`open`] reserves it. A
//! thread takes a chunk of the region and cuts blocks from it. A released
//! block goes to a list of the thread that releases it, and the next request
//! of the same class on that thread gets it. The region stays reserved until
//! the process ends, so an address inside it is always a block of the arena.

#![allow(
    unsafe_code,
    reason = "the system calls, and the lists inside the free blocks"
)]

use std::alloc::Layout;
use std::cell::Cell;
use std::ptr::{self, NonNull};
use std::sync::atomic::{
    AtomicBool, AtomicPtr, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

const REGION: usize = 16 << 20;
const CHUNK: usize = 256 << 10;
const ALIGN: usize = 16;
const CLASSES: usize = 128;
const LARGEST: usize = CLASSES * ALIGN;
const FIRST_CUT_CLASS: usize = CLASSES / 4;

static OPENED: AtomicBool = AtomicBool::new(false);
static START: AtomicPtr<u8> = AtomicPtr::new(ptr::null_mut());
static TAKEN: AtomicUsize = AtomicUsize::new(0);

struct Local {
    next: Cell<*mut u8>,
    left: Cell<usize>,
    free: [Cell<*mut u8>; CLASSES],
    large: Cell<u128>,
}

thread_local! {
    // The value is a constant and has no destructor, so the first use of a
    // thread does not allocate and a use at the end of a thread is valid.
    static LOCAL: Local = const {
        Local {
            next: Cell::new(ptr::null_mut()),
            left: Cell::new(0),
            free: [const { Cell::new(ptr::null_mut()) }; CLASSES],
            large: Cell::new(0),
        }
    };
}

/// Opens the arena of the process. A [`CountingAllocator`] with no limit then
/// serves its small requests from it.
///
/// Only a program that does one conversion and then ends calls this function,
/// because the arena keeps its memory until the process ends. The region has a
/// small fixed size. The system serves a request when the region has no room.
/// When the system gives no address space, the arena stays closed.
///
/// [`CountingAllocator`]: crate::CountingAllocator
pub fn open() {
    if !OPENED.swap(true, Relaxed) {
        START.store(system::reserve(), Release);
    }
}

#[inline(always)]
pub(crate) fn holds(block: *mut u8) -> bool {
    let start = START.load(Relaxed);
    !start.is_null() && block.addr().wrapping_sub(start.addr()) < REGION
}

#[inline(always)]
fn class(size: usize) -> usize {
    size.wrapping_sub(1) / ALIGN % CLASSES
}

#[inline(always)]
fn block_size(class: usize) -> usize {
    (class + 1) * ALIGN
}

/// Returns null when the arena does not serve the request.
#[inline(always)]
pub(crate) fn allocate(layout: Layout) -> *mut u8 {
    if layout.size() > LARGEST || layout.align() > ALIGN || START.load(Relaxed).is_null() {
        return ptr::null_mut();
    }
    let class = class(layout.size());
    LOCAL.with(|local| {
        let block = local.pop(class);
        if !block.is_null() {
            return block;
        }
        let bytes = block_size(class);
        if local.left.get() < bytes {
            return local.refill(bytes);
        }
        local.cut(bytes)
    })
}

/// # Safety
///
/// The arena holds `block`, `size` is the size of its last request, and the
/// caller does not use `block` again.
#[inline(always)]
pub(crate) unsafe fn release(block: *mut u8, size: usize) {
    // SAFETY: A block of the arena is not null. The caller gives the block back.
    // It has the bytes of the class of its last request, or more when that
    // request became smaller under a limit.
    LOCAL.with(|local| unsafe { local.push(NonNull::new_unchecked(block), class(size)) });
}

#[inline(always)]
pub(crate) fn resize_in_place(block: *mut u8, size: usize, new_size: usize) -> bool {
    if new_size > LARGEST {
        return false;
    }
    let bytes = block_size(class(size));
    let new_bytes = block_size(class(new_size));
    bytes == new_bytes
        || LOCAL.with(|local| {
            let room = bytes + local.left.get();
            let last = block.wrapping_add(bytes) == local.next.get() && new_bytes <= room;
            if last {
                local.next.set(block.wrapping_add(new_bytes));
                local.left.set(room - new_bytes);
            }
            last
        })
}

impl Local {
    #[inline(always)]
    fn cut(&self, bytes: usize) -> *mut u8 {
        let block = self.next.get();
        self.next.set(block.wrapping_add(bytes));
        self.left.set(self.left.get() - bytes);
        block
    }

    #[inline(always)]
    fn pop(&self, class: usize) -> *mut u8 {
        let first = &self.free[class];
        let block = first.get();
        if !block.is_null() {
            // SAFETY: `push` put `block` in the list, and it wrote the address
            // of the next free block, or null, at its start.
            first.set(unsafe { block.cast::<*mut u8>().read() });
        }
        block
    }

    /// # Safety
    ///
    /// The block is in the arena, it has the bytes of the class or more, and
    /// nothing uses it.
    #[inline(always)]
    unsafe fn push(&self, block: NonNull<u8>, class: usize) {
        let first = &self.free[class];
        // SAFETY: Nothing uses the block. Its size and its alignment are
        // `ALIGN` or more, so a pointer fits.
        unsafe { block.cast::<*mut u8>().write(first.get()) };
        first.set(block.as_ptr());
        if class >= FIRST_CUT_CLASS {
            self.large.set(self.large.get() | 1 << class);
        }
    }

    #[cold]
    #[inline(never)]
    fn refill(&self, bytes: usize) -> *mut u8 {
        let Some((start, room)) = self.large_block(bytes).or_else(new_chunk) else {
            return ptr::null_mut();
        };
        let left = self.left.get();
        if left > 0
            && let Some(rest) = NonNull::new(self.next.get())
        {
            // SAFETY: Nothing uses the rest of the old chunk. It is below
            // `bytes` and a multiple of 16, so it is the size of a class.
            unsafe { self.push(rest, class(left)) };
        }
        self.next.set(start);
        self.left.set(room);
        self.cut(bytes)
    }

    fn large_block(&self, bytes: usize) -> Option<(*mut u8, usize)> {
        loop {
            let class = (self.large.get() >> class(bytes)).checked_ilog2()? as usize + class(bytes);
            let block = self.pop(class);
            if !block.is_null() {
                return Some((block, block_size(class)));
            }
            self.large.set(self.large.get() & !(1 << class));
        }
    }
}

fn new_chunk() -> Option<(*mut u8, usize)> {
    if TAKEN.load(Relaxed) >= REGION {
        return None;
    }
    let offset = TAKEN.fetch_add(CHUNK, Relaxed);
    if offset >= REGION {
        return None;
    }
    let chunk = START.load(Acquire).wrapping_add(offset);
    system::commit(chunk).then_some((chunk, CHUNK))
}

#[cfg(all(
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64"),
    target_pointer_width = "64"
))]
mod system {
    use std::ptr;

    const PROT_READ: i32 = 0x1;
    const PROT_WRITE: i32 = 0x2;
    const MAP_PRIVATE: i32 = 0x2;
    const MAP_ANONYMOUS: i32 = if cfg!(target_os = "macos") {
        0x1000
    } else {
        0x20
    };
    const MAP_NORESERVE: i32 = if cfg!(target_os = "macos") {
        0x40
    } else {
        0x4000
    };

    unsafe extern "C" {
        fn mmap(
            start: *mut u8,
            bytes: usize,
            protection: i32,
            flags: i32,
            file: i32,
            offset: i64,
        ) -> *mut u8;
    }

    /// Reserves the region, or returns null. The system gives memory to a
    /// page at its first use.
    pub(super) fn reserve() -> *mut u8 {
        // SAFETY: A new private mapping at an address that the system selects
        // changes no memory that is in use.
        let start = unsafe {
            mmap(
                ptr::null_mut(),
                super::REGION,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE,
                -1,
                0,
            )
        };
        if start.addr() == usize::MAX {
            ptr::null_mut()
        } else {
            start
        }
    }

    pub(super) fn commit(_chunk: *mut u8) -> bool {
        true
    }
}

#[cfg(all(windows, target_env = "msvc", target_pointer_width = "64"))]
mod system {
    use std::ptr;

    const MEM_COMMIT: u32 = 0x1000;
    const MEM_RESERVE: u32 = 0x2000;
    const PAGE_READWRITE: u32 = 0x4;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(start: *mut u8, bytes: usize, kind: u32, protection: u32) -> *mut u8;
    }

    /// Reserves the region, or returns null. No part of it has memory.
    pub(super) fn reserve() -> *mut u8 {
        // SAFETY: A new region at an address that the system selects changes
        // no memory that is in use.
        unsafe { VirtualAlloc(ptr::null_mut(), super::REGION, MEM_RESERVE, PAGE_READWRITE) }
    }

    pub(super) fn commit(chunk: *mut u8) -> bool {
        // SAFETY: The chunk is a part of the region of `reserve`, and no
        // block of it is in use.
        !unsafe { VirtualAlloc(chunk, super::CHUNK, MEM_COMMIT, PAGE_READWRITE) }.is_null()
    }
}

/// On the other targets, the arena stays closed. On some of them, the first
/// use of a `thread_local` allocates, and that request would not end.
#[cfg(not(any(
    all(
        any(target_os = "macos", target_os = "linux"),
        any(target_arch = "aarch64", target_arch = "x86_64"),
        target_pointer_width = "64"
    ),
    all(windows, target_env = "msvc", target_pointer_width = "64")
)))]
mod system {
    pub(super) fn reserve() -> *mut u8 {
        std::ptr::null_mut()
    }

    pub(super) fn commit(_chunk: *mut u8) -> bool {
        false
    }
}
