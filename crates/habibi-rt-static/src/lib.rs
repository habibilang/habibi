//! The freestanding build of the runtime: `libhabibi_rt.a`, with its own allocator
//! and panic handler. Build it with `cargo build --profile rt -p habibi-rt-static`.
#![no_std]

use core::alloc::{GlobalAlloc, Layout};

pub use habibi_rt::*;

struct Libc;
unsafe impl GlobalAlloc for Libc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if l.align() <= 16 {
            habibi_rt::os::malloc(l.size())
        } else {
            core::ptr::null_mut()
        }
    }
    unsafe fn dealloc(&self, p: *mut u8, _: Layout) {
        habibi_rt::os::free(p)
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if l.align() <= 16 {
            habibi_rt::os::calloc(1, l.size())
        } else {
            core::ptr::null_mut()
        }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if l.align() <= 16 {
            habibi_rt::os::realloc(p, n)
        } else {
            core::ptr::null_mut()
        }
    }
}
#[global_allocator]
static A: Libc = Libc;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    habibi_rt::os::write_stderr(b"habibi runtime panic. Astaghfirullah.\n");
    habibi_rt::os::exit(70)
}

/// Unwind tables mention the personality routine, so a linker that keeps `.eh_frame` for the
/// arm64 objects needs the symbol to exist. Panics abort, so it is never called.
#[no_mangle]
pub extern "C" fn rust_eh_personality() {}
