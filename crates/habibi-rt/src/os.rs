//! The thin OS layer. Unix today (Linux, FreeBSD, macOS); Windows next.
use core::ffi::c_void;

#[cfg(unix)]
#[allow(unknown_lints, suspicious_runtime_symbol_definitions)] // pointer types differ from c_void but are ABI-identical
mod sys {
    use core::ffi::c_void;
    extern "C" {
        pub fn malloc(n: usize) -> *mut u8;
        pub fn calloc(n: usize, m: usize) -> *mut u8;
        pub fn realloc(p: *mut u8, n: usize) -> *mut u8;
        pub fn free(p: *mut u8);
        pub fn write(fd: i32, buf: *const u8, n: usize) -> isize;
        pub fn read(fd: i32, buf: *mut u8, n: usize) -> isize;
        pub fn _exit(code: i32) -> !;
        pub fn getenv(name: *const u8) -> *const u8;
        pub fn usleep(us: u32) -> i32;
        pub fn sched_yield() -> i32;
        pub fn sysconf(name: i32) -> i64;
        pub fn fflush(stream: *mut c_void) -> i32;
        pub fn pthread_create(
            t: *mut usize,
            attr: *const c_void,
            f: extern "C" fn(*mut c_void) -> *mut c_void,
            arg: *mut c_void,
        ) -> i32;
        pub fn pthread_join(t: usize, ret: *mut *mut c_void) -> i32;
        pub fn pthread_mutex_init(m: *mut c_void, attr: *const c_void) -> i32;
        pub fn pthread_mutex_lock(m: *mut c_void) -> i32;
        pub fn pthread_mutex_unlock(m: *mut c_void) -> i32;
        pub fn pthread_mutex_destroy(m: *mut c_void) -> i32;
        pub fn pthread_cond_init(c: *mut c_void, attr: *const c_void) -> i32;
        pub fn pthread_cond_wait(c: *mut c_void, m: *mut c_void) -> i32;
        pub fn pthread_cond_timedwait(c: *mut c_void, m: *mut c_void, ts: *const [i64; 2]) -> i32;
        pub fn pthread_cond_signal(c: *mut c_void) -> i32;
        pub fn pthread_cond_destroy(c: *mut c_void) -> i32;
        pub fn clock_gettime(id: i32, ts: *mut [i64; 2]) -> i32;
        pub fn pthread_attr_init(a: *mut c_void) -> i32;
        pub fn pthread_attr_setstacksize(a: *mut c_void, n: usize) -> i32;
        pub fn pthread_attr_destroy(a: *mut c_void) -> i32;
        pub fn pthread_key_create(k: *mut u32, d: *const c_void) -> i32;
        pub fn pthread_getspecific(k: u32) -> *mut c_void;
        pub fn pthread_setspecific(k: u32, v: *const c_void) -> i32;
    }
}

#[allow(unused_imports)]
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering::*};
#[cfg(unix)]
pub use sys::{calloc, free, malloc, realloc};

#[cfg(unix)]
pub fn write_all(fd: i32, mut b: &[u8]) {
    while !b.is_empty() {
        let n = unsafe { sys::write(fd, b.as_ptr(), b.len()) };
        if n <= 0 {
            return;
        }
        b = &b[n as usize..];
    }
}
#[cfg(unix)]
pub fn write_stdout(b: &[u8]) {
    // Text printed by C libraries (puts, printf) sits in libc's buffer. Flush it
    // first so output from C and from Habibi++ comes out in the order it was written.
    unsafe { sys::fflush(core::ptr::null_mut()) };
    write_all(1, b)
}
#[cfg(unix)]
pub fn write_stderr(b: &[u8]) {
    write_all(2, b)
}
#[cfg(unix)]
pub fn read_stdin(b: &mut [u8]) -> isize {
    unsafe { sys::read(0, b.as_mut_ptr(), b.len()) }
}
#[cfg(unix)]
pub fn exit(code: i32) -> ! {
    unsafe { sys::_exit(code) }
}
#[cfg(unix)]
pub fn env_is_set(name: &[u8]) -> bool {
    unsafe { !sys::getenv(name.as_ptr()).is_null() }
}
/// Let another thread run.
#[cfg(unix)]
pub fn yield_now() {
    unsafe { sys::sched_yield() };
}
/// Sleep for `us` microseconds.
#[cfg(unix)]
pub fn sleep_us(us: u32) {
    unsafe { sys::usleep(us) };
}
/// Online processors (0 when the system does not say).
#[cfg(unix)]
pub fn cpu_count() -> i64 {
    // _SC_NPROCESSORS_ONLN is 84 on Linux and 58 on macOS and FreeBSD.
    let name = if cfg!(target_os = "linux") { 84 } else { 58 };
    unsafe { sys::sysconf(name).max(0) }
}
#[cfg(unix)]
pub fn sleep_ms(ms: u64) {
    let mut left = ms;
    while left > 0 {
        let step = left.min(1000);
        unsafe { sys::usleep((step * 1000) as u32) };
        left -= step;
    }
}

/// `CLOCK_MONOTONIC` is 1 on Linux, 4 on FreeBSD and 6 on macOS.
#[cfg(unix)]
#[cfg(target_os = "macos")]
const CLOCK_MONOTONIC: i32 = 6;
#[cfg(unix)]
#[cfg(target_os = "freebsd")]
const CLOCK_MONOTONIC: i32 = 4;
#[cfg(unix)]
#[cfg(not(any(target_os = "macos", target_os = "freebsd")))]
const CLOCK_MONOTONIC: i32 = 1;

/// Monotonic clock in nanoseconds.
#[cfg(unix)]
pub fn mono_ns() -> i64 {
    let mut t = [0i64; 2];
    unsafe { sys::clock_gettime(CLOCK_MONOTONIC, &mut t) };
    t[0] * 1_000_000_000 + t[1]
}

/// A one-permit parking spot: `unpark` before `park` is not lost. One per worker thread and per
/// thread that waits for a coroutine (`main`).
#[cfg(unix)]
#[repr(C, align(16))]
pub struct Parker {
    // pthread_mutex_t / pthread_cond_t are at most 64 / 48 bytes on the supported systems.
    mu: core::cell::UnsafeCell<[u64; 16]>,
    cv: core::cell::UnsafeCell<[u64; 16]>,
    permit: AtomicU32,
}
#[cfg(unix)]
unsafe impl Sync for Parker {}
#[cfg(unix)]
impl Parker {
    pub const fn new() -> Parker {
        Parker {
            mu: core::cell::UnsafeCell::new([0; 16]),
            cv: core::cell::UnsafeCell::new([0; 16]),
            permit: AtomicU32::new(0),
        }
    }
    pub unsafe fn init(&self) {
        sys::pthread_mutex_init(self.mu.get() as *mut c_void, core::ptr::null());
        sys::pthread_cond_init(self.cv.get() as *mut c_void, core::ptr::null());
    }
    pub unsafe fn destroy(&self) {
        sys::pthread_cond_destroy(self.cv.get() as *mut c_void);
        sys::pthread_mutex_destroy(self.mu.get() as *mut c_void);
    }
    /// Wait for a permit (`timeout_ns < 0`: as long as it takes). Consumes the permit.
    pub unsafe fn park(&self, timeout_ns: i64) {
        let (m, c) = (self.mu.get() as *mut c_void, self.cv.get() as *mut c_void);
        sys::pthread_mutex_lock(m);
        if timeout_ns < 0 {
            while self.permit.load(Acquire) == 0 {
                sys::pthread_cond_wait(c, m);
            }
        } else if self.permit.load(Acquire) == 0 {
            // pthread_cond_timedwait takes an absolute CLOCK_REALTIME time.
            let mut now = [0i64; 2];
            sys::clock_gettime(0, &mut now);
            let t = now[0] * 1_000_000_000 + now[1] + timeout_ns;
            let ts = [t / 1_000_000_000, t % 1_000_000_000];
            sys::pthread_cond_timedwait(c, m, &ts);
        }
        self.permit.store(0, Release);
        sys::pthread_mutex_unlock(m);
    }
    pub unsafe fn unpark(&self) {
        let (m, c) = (self.mu.get() as *mut c_void, self.cv.get() as *mut c_void);
        sys::pthread_mutex_lock(m);
        self.permit.store(1, Release);
        sys::pthread_cond_signal(c);
        sys::pthread_mutex_unlock(m);
    }
}

#[cfg(unix)]
struct Start {
    f: extern "C" fn(usize),
    arg: usize,
}

#[cfg(unix)]
extern "C" fn trampoline(p: *mut c_void) -> *mut c_void {
    unsafe {
        let s = &*(p as *const Start);
        let (f, arg) = (s.f, s.arg);
        free(p as *mut u8);
        f(arg);
    }
    core::ptr::null_mut()
}

#[cfg(unix)]
pub fn thread_spawn(f: extern "C" fn(usize), arg: usize) -> Option<usize> {
    unsafe {
        let s = malloc(core::mem::size_of::<Start>()) as *mut Start;
        if s.is_null() {
            return None;
        }
        s.write(Start { f, arg });
        // Worker threads run whole programs (`main` is a task), so give them the main thread's
        // room, not the system default (512 KB on macOS). The memory is only touched when used.
        let mut attr = [0u64; 16];
        let a = attr.as_mut_ptr() as *mut c_void;
        let have_attr = sys::pthread_attr_init(a) == 0;
        if have_attr {
            sys::pthread_attr_setstacksize(a, 16 << 20);
        }
        let mut t = 0usize;
        let attr_ptr = if have_attr {
            a as *const c_void
        } else {
            core::ptr::null()
        };
        let rc = sys::pthread_create(&mut t, attr_ptr, trampoline, s as *mut c_void);
        if have_attr {
            sys::pthread_attr_destroy(a);
        }
        if rc != 0 {
            free(s as *mut u8);
            return None;
        }
        Some(t)
    }
}
#[cfg(unix)]
pub fn thread_join(t: usize) {
    unsafe { sys::pthread_join(t, core::ptr::null_mut()) };
}

// One thread-local pointer, through the OS key API (stable Rust has no TLS statics).
#[cfg(unix)]
static KEY: AtomicU32 = AtomicU32::new(0);
#[cfg(unix)]
static KEY_STATE: AtomicUsize = AtomicUsize::new(0);

#[cfg(unix)]
fn key() -> u32 {
    loop {
        match KEY_STATE.load(Acquire) {
            2 => return KEY.load(Relaxed),
            0 => {
                if KEY_STATE.compare_exchange(0, 1, AcqRel, Relaxed).is_ok() {
                    let mut k = 0u32;
                    unsafe { sys::pthread_key_create(&mut k, core::ptr::null()) };
                    KEY.store(k, Relaxed);
                    KEY_STATE.store(2, Release);
                }
            }
            _ => core::hint::spin_loop(),
        }
    }
}
#[cfg(unix)]
pub fn tls_get() -> usize {
    unsafe { sys::pthread_getspecific(key()) as usize }
}
#[cfg(unix)]
pub fn tls_set(v: usize) {
    unsafe { sys::pthread_setspecific(key(), v as *const c_void) };
}

// ----------------------------------------------------------------- sockets (unix)

#[cfg(unix)]
mod net {
    extern "C" {
        pub fn socket(domain: i32, ty: i32, proto: i32) -> i32;
        pub fn setsockopt(fd: i32, level: i32, name: i32, val: *const u8, len: u32) -> i32;
        pub fn bind(fd: i32, addr: *const u8, len: u32) -> i32;
        pub fn listen(fd: i32, backlog: i32) -> i32;
        pub fn accept(fd: i32, addr: *mut u8, len: *mut u32) -> i32;
        pub fn getsockname(fd: i32, addr: *mut u8, len: *mut u32) -> i32;
        pub fn close(fd: i32) -> i32;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub const SOL_SOCKET: i32 = 1;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub const SO_REUSEADDR: i32 = 2;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub const SOL_SOCKET: i32 = 0xffff;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub const SO_REUSEADDR: i32 = 4;
}

/// An IPv4 `sockaddr_in` for 0.0.0.0:port in this OS's layout.
#[cfg(unix)]
fn sockaddr_any(port: u16) -> [u8; 16] {
    let mut a = [0u8; 16];
    let p = port.to_be_bytes();
    if cfg!(any(target_os = "linux", target_os = "android")) {
        a[0] = 2; // sin_family (u16, little endian)
        a[2] = p[0];
        a[3] = p[1];
    } else {
        a[0] = 16; // sin_len
        a[1] = 2; // sin_family
        a[2] = p[0];
        a[3] = p[1];
    }
    a
}

/// Listen on all interfaces. Returns (fd, actual port) or None.
#[cfg(unix)]
pub fn tcp_listen(port: u16) -> Option<(i32, u16)> {
    unsafe {
        let fd = net::socket(2, 1, 0);
        if fd < 0 {
            return None;
        }
        let one = 1i32.to_ne_bytes();
        net::setsockopt(fd, net::SOL_SOCKET, net::SO_REUSEADDR, one.as_ptr(), 4);
        let addr = sockaddr_any(port);
        if net::bind(fd, addr.as_ptr(), 16) != 0 || net::listen(fd, 16) != 0 {
            net::close(fd);
            return None;
        }
        let mut out = [0u8; 16];
        let mut len = 16u32;
        net::getsockname(fd, out.as_mut_ptr(), &mut len);
        Some((fd, u16::from_be_bytes([out[2], out[3]])))
    }
}
#[cfg(unix)]
pub fn tcp_accept(fd: i32) -> i32 {
    unsafe { net::accept(fd, core::ptr::null_mut(), core::ptr::null_mut()) }
}
#[cfg(unix)]
pub fn fd_read(fd: i32, b: &mut [u8]) -> isize {
    unsafe { sys::read(fd, b.as_mut_ptr(), b.len()) }
}
#[cfg(unix)]
pub fn fd_close(fd: i32) {
    unsafe { net::close(fd) };
}

/// The value of an environment variable (name NUL-terminated), as bytes.
#[cfg(unix)]
pub fn env_get(name: &[u8]) -> Option<&'static [u8]> {
    unsafe {
        let p = sys::getenv(name.as_ptr());
        if p.is_null() {
            return None;
        }
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        Some(core::slice::from_raw_parts(p, n))
    }
}

/// A changing number for seeding luck.
#[cfg(unix)]
pub fn monotonic_ticks() -> u64 {
    let mut t = [0i64; 2];
    unsafe { sys::clock_gettime(CLOCK_MONOTONIC, &mut t) };
    let (s, ns) = (t[0], t[1]);
    (s as u64)
        .wrapping_mul(1_000_000_007)
        .wrapping_add(ns as u64)
}

// ===================================================================== Windows
//
// The same functions as the Unix layer, on kernel32 and ws2_32. Written without being able
// to compile it here (this environment has no Windows Rust standard library); CI builds it.

#[cfg(windows)]
mod win {
    use core::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetProcessHeap() -> *mut c_void;
        pub fn HeapAlloc(heap: *mut c_void, flags: u32, bytes: usize) -> *mut u8;
        pub fn HeapReAlloc(heap: *mut c_void, flags: u32, mem: *mut u8, bytes: usize) -> *mut u8;
        pub fn HeapFree(heap: *mut c_void, flags: u32, mem: *mut u8) -> i32;
        pub fn GetStdHandle(which: u32) -> *mut c_void;
        pub fn WriteFile(
            h: *mut c_void,
            buf: *const u8,
            n: u32,
            written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        pub fn ReadFile(
            h: *mut c_void,
            buf: *mut u8,
            n: u32,
            read: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        pub fn ExitProcess(code: u32) -> !;
        pub fn GetEnvironmentVariableA(name: *const u8, buf: *mut u8, size: u32) -> u32;
        pub fn Sleep(ms: u32);
        pub fn SwitchToThread() -> i32;
        pub fn CreateThread(
            attrs: *mut c_void,
            stack: usize,
            f: unsafe extern "system" fn(*mut c_void) -> u32,
            arg: *mut c_void,
            flags: u32,
            id: *mut u32,
        ) -> *mut c_void;
        pub fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
        pub fn CloseHandle(h: *mut c_void) -> i32;
        pub fn TlsAlloc() -> u32;
        pub fn TlsGetValue(i: u32) -> *mut c_void;
        pub fn TlsSetValue(i: u32, v: *const c_void) -> i32;
        pub fn QueryPerformanceCounter(out: *mut i64) -> i32;
        pub fn QueryPerformanceFrequency(out: *mut i64) -> i32;
    }
    #[link(name = "ws2_32")]
    extern "system" {
        pub fn WSAStartup(version: u16, data: *mut u8) -> i32;
        pub fn socket(af: i32, ty: i32, proto: i32) -> usize;
        pub fn bind(s: usize, addr: *const u8, len: i32) -> i32;
        pub fn listen(s: usize, backlog: i32) -> i32;
        pub fn accept(s: usize, addr: *mut u8, len: *mut i32) -> usize;
        pub fn getsockname(s: usize, addr: *mut u8, len: *mut i32) -> i32;
        pub fn recv(s: usize, buf: *mut u8, n: i32, flags: i32) -> i32;
        pub fn send(s: usize, buf: *const u8, n: i32, flags: i32) -> i32;
        pub fn closesocket(s: usize) -> i32;
    }
}

#[cfg(windows)]
pub unsafe fn malloc(n: usize) -> *mut u8 {
    win::HeapAlloc(win::GetProcessHeap(), 0, n)
}
#[cfg(windows)]
pub unsafe fn calloc(n: usize, m: usize) -> *mut u8 {
    win::HeapAlloc(win::GetProcessHeap(), 8, n * m) // HEAP_ZERO_MEMORY
}
#[cfg(windows)]
pub unsafe fn realloc(p: *mut u8, n: usize) -> *mut u8 {
    if p.is_null() {
        malloc(n)
    } else {
        win::HeapReAlloc(win::GetProcessHeap(), 0, p, n)
    }
}
#[cfg(windows)]
pub unsafe fn free(p: *mut u8) {
    if !p.is_null() {
        win::HeapFree(win::GetProcessHeap(), 0, p);
    }
}

/// `fd` 1 and 2 are stdout and stderr; anything else is a socket.
#[cfg(windows)]
pub fn write_all(fd: i32, mut b: &[u8]) {
    while !b.is_empty() {
        let n = unsafe {
            if fd == 1 || fd == 2 {
                let mut done = 0u32;
                let h = win::GetStdHandle(if fd == 1 {
                    -11i32 as u32
                } else {
                    -12i32 as u32
                });
                if win::WriteFile(
                    h,
                    b.as_ptr(),
                    b.len().min(1 << 20) as u32,
                    &mut done,
                    core::ptr::null_mut(),
                ) == 0
                {
                    return;
                }
                done as i32
            } else {
                win::send(fd as usize, b.as_ptr(), b.len().min(1 << 20) as i32, 0)
            }
        };
        if n <= 0 {
            return;
        }
        b = &b[n as usize..];
    }
}
#[cfg(windows)]
pub fn write_stdout(b: &[u8]) {
    write_all(1, b)
}
#[cfg(windows)]
pub fn write_stderr(b: &[u8]) {
    write_all(2, b)
}
#[cfg(windows)]
pub fn read_stdin(b: &mut [u8]) -> isize {
    let mut n = 0u32;
    unsafe {
        let h = win::GetStdHandle(-10i32 as u32);
        if win::ReadFile(
            h,
            b.as_mut_ptr(),
            b.len() as u32,
            &mut n,
            core::ptr::null_mut(),
        ) == 0
        {
            return 0; // end of input (a closed pipe reports an error)
        }
    }
    n as isize
}
#[cfg(windows)]
pub fn exit(code: i32) -> ! {
    unsafe { win::ExitProcess(code as u32) }
}
#[cfg(windows)]
pub fn env_is_set(name: &[u8]) -> bool {
    let mut probe = [0u8; 1];
    unsafe { win::GetEnvironmentVariableA(name.as_ptr(), probe.as_mut_ptr(), 0) != 0 }
}
#[cfg(windows)]
pub fn env_get(name: &[u8]) -> Option<&'static [u8]> {
    unsafe {
        let need = win::GetEnvironmentVariableA(name.as_ptr(), core::ptr::null_mut(), 0) as usize;
        if need == 0 {
            return None;
        }
        // Leaked on purpose: callers want a 'static slice and ask rarely.
        let buf = malloc(need);
        let got = win::GetEnvironmentVariableA(name.as_ptr(), buf, need as u32) as usize;
        Some(core::slice::from_raw_parts(buf, got))
    }
}
#[cfg(windows)]
pub fn yield_now() {
    unsafe { win::SwitchToThread() };
}
#[cfg(windows)]
pub fn sleep_us(us: u32) {
    unsafe { win::Sleep(us.div_ceil(1000)) };
}
#[cfg(windows)]
pub fn cpu_count() -> i64 {
    0
}
#[cfg(windows)]
pub fn sleep_ms(ms: u64) {
    let mut left = ms;
    while left > 0 {
        let step = left.min(1_000_000);
        unsafe { win::Sleep(step as u32) };
        left -= step;
    }
}

#[cfg(windows)]
struct WinStart {
    f: extern "C" fn(usize),
    arg: usize,
}
#[cfg(windows)]
unsafe extern "system" fn win_trampoline(p: *mut c_void) -> u32 {
    let s = &*(p as *const WinStart);
    let (f, arg) = (s.f, s.arg);
    free(p as *mut u8);
    f(arg);
    0
}
#[cfg(windows)]
pub fn thread_spawn(f: extern "C" fn(usize), arg: usize) -> Option<usize> {
    unsafe {
        let s = malloc(core::mem::size_of::<WinStart>()) as *mut WinStart;
        if s.is_null() {
            return None;
        }
        s.write(WinStart { f, arg });
        let h = win::CreateThread(
            core::ptr::null_mut(),
            0,
            win_trampoline,
            s as *mut c_void,
            0,
            core::ptr::null_mut(),
        );
        if h.is_null() {
            free(s as *mut u8);
            return None;
        }
        Some(h as usize)
    }
}
#[cfg(windows)]
pub fn thread_join(t: usize) {
    unsafe {
        win::WaitForSingleObject(t as *mut c_void, 0xffff_ffff);
        win::CloseHandle(t as *mut c_void);
    }
}

/// Monotonic clock in nanoseconds.
#[cfg(windows)]
pub fn mono_ns() -> i64 {
    let (mut c, mut f) = (0i64, 1i64);
    unsafe {
        win::QueryPerformanceCounter(&mut c);
        win::QueryPerformanceFrequency(&mut f);
    }
    ((c as i128 * 1_000_000_000) / f.max(1) as i128) as i64
}

/// One-permit parking spot. Windows polls with `Sleep` (no condition variables are imported yet).
#[cfg(windows)]
pub struct Parker {
    permit: AtomicU32,
}
#[cfg(windows)]
unsafe impl Sync for Parker {}
#[cfg(windows)]
impl Parker {
    pub const fn new() -> Parker {
        Parker {
            permit: AtomicU32::new(0),
        }
    }
    pub unsafe fn init(&self) {}
    pub unsafe fn destroy(&self) {}
    pub unsafe fn park(&self, timeout_ns: i64) {
        let mut left = if timeout_ns < 0 {
            i64::MAX
        } else {
            timeout_ns / 1_000_000 + 1
        };
        while self.permit.load(Acquire) == 0 && left > 0 {
            win::Sleep(1);
            left -= 1;
        }
        self.permit.store(0, Release);
    }
    pub unsafe fn unpark(&self) {
        self.permit.store(1, Release);
    }
}

#[cfg(windows)]
static TLS_INDEX: AtomicU32 = AtomicU32::new(0);
#[cfg(windows)]
static TLS_STATE: AtomicUsize = AtomicUsize::new(0);
#[cfg(windows)]
fn tls_index() -> u32 {
    loop {
        match TLS_STATE.load(Acquire) {
            2 => return TLS_INDEX.load(Relaxed),
            0 => {
                if TLS_STATE.compare_exchange(0, 1, AcqRel, Relaxed).is_ok() {
                    TLS_INDEX.store(unsafe { win::TlsAlloc() }, Relaxed);
                    TLS_STATE.store(2, Release);
                }
            }
            _ => core::hint::spin_loop(),
        }
    }
}
#[cfg(windows)]
pub fn tls_get() -> usize {
    unsafe { win::TlsGetValue(tls_index()) as usize }
}
#[cfg(windows)]
pub fn tls_set(v: usize) {
    unsafe { win::TlsSetValue(tls_index(), v as *const c_void) };
}

#[cfg(windows)]
pub fn monotonic_ticks() -> u64 {
    let mut t = 0i64;
    unsafe { win::QueryPerformanceCounter(&mut t) };
    (t as u64).wrapping_mul(1_000_000_007)
}

#[cfg(windows)]
static WSA_STATE: AtomicUsize = AtomicUsize::new(0);
#[cfg(windows)]
fn wsa_start() {
    loop {
        match WSA_STATE.load(Acquire) {
            2 => return,
            0 => {
                if WSA_STATE.compare_exchange(0, 1, AcqRel, Relaxed).is_ok() {
                    let mut data = [0u8; 512];
                    unsafe { win::WSAStartup(0x0202, data.as_mut_ptr()) };
                    WSA_STATE.store(2, Release);
                }
            }
            _ => core::hint::spin_loop(),
        }
    }
}
/// Listen on all interfaces. Returns (socket, actual port) or None.
#[cfg(windows)]
pub fn tcp_listen(port: u16) -> Option<(i32, u16)> {
    wsa_start();
    unsafe {
        let s = win::socket(2, 1, 6);
        if s == usize::MAX {
            return None;
        }
        let mut addr = [0u8; 16];
        addr[0] = 2; // AF_INET
        addr[2..4].copy_from_slice(&port.to_be_bytes());
        if win::bind(s, addr.as_ptr(), 16) != 0 || win::listen(s, 16) != 0 {
            win::closesocket(s);
            return None;
        }
        let mut out = [0u8; 16];
        let mut len = 16i32;
        win::getsockname(s, out.as_mut_ptr(), &mut len);
        Some((s as i32, u16::from_be_bytes([out[2], out[3]])))
    }
}
#[cfg(windows)]
pub fn tcp_accept(fd: i32) -> i32 {
    let c = unsafe { win::accept(fd as usize, core::ptr::null_mut(), core::ptr::null_mut()) };
    if c == usize::MAX {
        -1
    } else {
        c as i32
    }
}
#[cfg(windows)]
pub fn fd_read(fd: i32, b: &mut [u8]) -> isize {
    unsafe { win::recv(fd as usize, b.as_mut_ptr(), b.len() as i32, 0) as isize }
}
#[cfg(windows)]
pub fn fd_close(fd: i32) {
    unsafe { win::closesocket(fd as usize) };
}
