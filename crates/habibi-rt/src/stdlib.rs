//! The runtime half of the standard library: text, math, files, processes, sockets and raw
//! memory. Every function is a row in `habibi_ir::builtins::SPECS`. They are plain
//! `extern "C"` functions over the same heap objects as the rest of the runtime.
use super::*;
#[cfg(unix)]
use alloc::vec;

fn s(p: P) -> &'static [u8] {
    unsafe { bytes(p) }
}

fn text(v: &[u8]) -> P {
    unsafe { make_str(v) }
}

fn fail(parts: &[&[u8]]) {
    let mut m = Vec::new();
    for p in parts {
        m.extend_from_slice(p);
    }
    raise_text(&m);
}

fn num(v: i64) -> Vec<u8> {
    let mut o = Vec::new();
    fmt_int(v, &mut o);
    o
}

// ------------------------------------------------------------ process and console

static ARGC: AtomicUsize = AtomicUsize::new(0);
static ARGV: AtomicUsize = AtomicUsize::new(0);

/// Called first thing by `main` with what the C runtime handed it.
#[no_mangle]
pub unsafe extern "C" fn hb_set_args(argc: i32, argv: *const *const u8) {
    ARGC.store(argc.max(0) as usize, Relaxed);
    ARGV.store(argv as usize, Relaxed);
}

/// The command-line arguments after the program name.
#[no_mangle]
pub unsafe extern "C" fn hb_args() -> P {
    let list = hb_alloc_list(1);
    let (n, v) = (ARGC.load(Relaxed), ARGV.load(Relaxed) as *const *const u8);
    if v.is_null() {
        return list;
    }
    for i in 1..n {
        let p = *v.add(i);
        if p.is_null() {
            break;
        }
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1;
        }
        hb_push(list, text(core::slice::from_raw_parts(p, len)) as usize);
    }
    list
}

#[no_mangle]
pub unsafe extern "C" fn hb_exit(code: i64) -> ! {
    os::exit(code as i32)
}

fn cname(p: P) -> Vec<u8> {
    let mut v = s(p).to_vec();
    v.push(0);
    v
}

#[no_mangle]
pub unsafe extern "C" fn hb_env(key: P) -> P {
    text(os::env_get(&cname(key)).unwrap_or(b""))
}

#[no_mangle]
pub unsafe extern "C" fn hb_has_env(key: P) -> u8 {
    os::env_is_set(&cname(key)) as u8
}

#[no_mangle]
pub unsafe extern "C" fn hb_print(x: P) {
    os::write_stdout(s(x));
}

#[no_mangle]
pub unsafe extern "C" fn hb_eprint(x: P) {
    os::write_stderr(s(x));
}

#[no_mangle]
pub unsafe extern "C" fn hb_eprintln(x: P) {
    let mut v = s(x).to_vec();
    v.push(b'\n');
    os::write_stderr(&v);
}

#[no_mangle]
pub unsafe extern "C" fn hb_read_all() -> P {
    let mut all = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = os::read_stdin(&mut buf);
        if n <= 0 {
            break;
        }
        all.extend_from_slice(&buf[..n as usize]);
    }
    text(&all)
}

// ------------------------------------------------------------------------ math

extern "C" {
    fn sqrt(x: f64) -> f64;
    fn sin(x: f64) -> f64;
    fn cos(x: f64) -> f64;
    fn tan(x: f64) -> f64;
    fn log(x: f64) -> f64;
    fn exp(x: f64) -> f64;
    fn pow(x: f64, y: f64) -> f64;
    fn floor(x: f64) -> f64;
    fn ceil(x: f64) -> f64;
    fn round(x: f64) -> f64;
}

#[no_mangle]
pub extern "C" fn hb_sqrt(x: f64) -> f64 {
    unsafe { sqrt(x) }
}
#[no_mangle]
pub extern "C" fn hb_sin(x: f64) -> f64 {
    unsafe { sin(x) }
}
#[no_mangle]
pub extern "C" fn hb_cos(x: f64) -> f64 {
    unsafe { cos(x) }
}
#[no_mangle]
pub extern "C" fn hb_tan(x: f64) -> f64 {
    unsafe { tan(x) }
}
#[no_mangle]
pub extern "C" fn hb_log(x: f64) -> f64 {
    unsafe { log(x) }
}
#[no_mangle]
pub extern "C" fn hb_exp(x: f64) -> f64 {
    unsafe { exp(x) }
}
#[no_mangle]
pub extern "C" fn hb_pow(x: f64, y: f64) -> f64 {
    unsafe { pow(x, y) }
}
#[no_mangle]
pub extern "C" fn hb_floor(x: f64) -> f64 {
    unsafe { floor(x) }
}
#[no_mangle]
pub extern "C" fn hb_ceil(x: f64) -> f64 {
    unsafe { ceil(x) }
}
#[no_mangle]
pub extern "C" fn hb_round(x: f64) -> f64 {
    unsafe { round(x) }
}
#[no_mangle]
pub extern "C" fn hb_truncate(x: f64) -> i64 {
    x as i64
}
#[no_mangle]
pub extern "C" fn hb_abs_i(x: i64) -> i64 {
    x.wrapping_abs()
}
#[no_mangle]
pub extern "C" fn hb_abs_f(x: f64) -> f64 {
    if x < 0.0 {
        -x
    } else {
        x
    }
}
#[no_mangle]
pub extern "C" fn hb_min_i(a: i64, b: i64) -> i64 {
    a.min(b)
}
#[no_mangle]
pub extern "C" fn hb_max_i(a: i64, b: i64) -> i64 {
    a.max(b)
}
#[no_mangle]
pub extern "C" fn hb_min_f(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}
#[no_mangle]
pub extern "C" fn hb_max_f(a: f64, b: f64) -> f64 {
    if b > a {
        b
    } else {
        a
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_to_float(x: P) -> f64 {
    let t = s(x);
    let t = core::str::from_utf8(t).unwrap_or("").trim();
    match parse_f64(t) {
        Some(v) => v,
        None => {
            fail(&[b"'", s(x), b"' is not a number habibi"]);
            0.0
        }
    }
}

fn parse_f64(t: &str) -> Option<f64> {
    let b = t.as_bytes();
    let (mut i, mut neg) = (0, false);
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
        neg = b[i] == b'-';
        i += 1;
    }
    let (mut mant, mut digits, mut exp10): (u64, usize, i32) = (0, 0, 0);
    let mut seen_dot = false;
    while i < b.len() {
        match b[i] {
            c @ b'0'..=b'9' => {
                digits += 1;
                if mant < 1_000_000_000_000_000_000 {
                    mant = mant * 10 + (c - b'0') as u64;
                    if seen_dot {
                        exp10 -= 1;
                    }
                } else if !seen_dot {
                    exp10 += 1;
                }
            }
            b'.' if !seen_dot => seen_dot = true,
            _ => break,
        }
        i += 1;
    }
    if digits == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let e = core::str::from_utf8(&b[i + 1..]).ok()?;
        exp10 += e.strip_prefix('+').unwrap_or(e).parse::<i32>().ok()?;
        i = b.len();
    }
    if i != b.len() {
        return None;
    }
    let v = mant as f64 * unsafe { pow(10.0, exp10 as f64) };
    Some(if neg { -v } else { v })
}

/// `fixed(x, 2)` is "3.14".
#[no_mangle]
pub unsafe extern "C" fn hb_fixed(x: f64, decimals: i64) -> P {
    let d = decimals.clamp(0, 15) as u32;
    if x.is_nan() || x.abs() >= 1e15 {
        return hb_str_from_float(x);
    }
    let scale = 10u64.pow(d);
    let scaled = (hb_abs_f(x) * scale as f64 + 0.5) as u64;
    let (whole, frac) = (scaled / scale, scaled % scale);
    let mut out = Vec::new();
    if x < 0.0 && scaled != 0 {
        out.push(b'-');
    }
    fmt_int(whole as i64, &mut out);
    if d > 0 {
        out.push(b'.');
        let f = num(frac as i64);
        out.extend(core::iter::repeat(b'0').take(d as usize - f.len()));
        out.extend_from_slice(&f);
    }
    text(&out)
}

// ------------------------------------------------------------------------ text

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

#[no_mangle]
pub unsafe extern "C" fn hb_trim(x: P) -> P {
    text(s(x).trim_ascii())
}
#[no_mangle]
pub unsafe extern "C" fn hb_trim_start(x: P) -> P {
    let t = s(x);
    text(&t[t.iter().position(|b| !is_space(*b)).unwrap_or(t.len())..])
}
#[no_mangle]
pub unsafe extern "C" fn hb_trim_end(x: P) -> P {
    let t = s(x);
    text(&t[..t.iter().rposition(|b| !is_space(*b)).map_or(0, |i| i + 1)])
}

#[no_mangle]
pub unsafe extern "C" fn hb_replace(x: P, from: P, to: P) -> P {
    let (t, f, r) = (s(x), s(from), s(to));
    if f.is_empty() {
        return text(t);
    }
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = find_at(t, f, at) {
        out.extend_from_slice(&t[at..i]);
        out.extend_from_slice(r);
        at = i + f.len();
    }
    out.extend_from_slice(&t[at..]);
    if out.len() > 64 << 20 {
        fail(&[b"That replacement is too long habibi"]);
        return text(b"");
    }
    text(&out)
}

#[no_mangle]
pub unsafe extern "C" fn hb_starts_with(x: P, p: P) -> u8 {
    s(x).starts_with(s(p)) as u8
}
#[no_mangle]
pub unsafe extern "C" fn hb_ends_with(x: P, p: P) -> u8 {
    s(x).ends_with(s(p)) as u8
}
#[no_mangle]
pub unsafe extern "C" fn hb_index_of(x: P, sub: P) -> i64 {
    find_at(s(x), s(sub), 0).map_or(-1, |i| i as i64)
}

#[no_mangle]
pub unsafe extern "C" fn hb_byte_at(x: P, i: i64) -> i64 {
    let t = s(x);
    if i < 0 || i as usize >= t.len() {
        fail(&[
            b"Index ",
            &num(i),
            b" is out of bounds habibi (length ",
            &num(t.len() as i64),
            b")",
        ]);
        return 0;
    }
    t[i as usize] as i64
}

fn rune_starts(t: &[u8]) -> impl Iterator<Item = usize> + '_ {
    t.iter()
        .enumerate()
        .filter(|(_, b)| (**b & 0xC0) != 0x80)
        .map(|(i, _)| i)
}

#[no_mangle]
pub unsafe extern "C" fn hb_rune_len(x: P) -> i64 {
    rune_starts(s(x)).count() as i64
}

#[no_mangle]
pub unsafe extern "C" fn hb_char_at(x: P, i: i64) -> P {
    let t = s(x);
    let starts: Vec<usize> = rune_starts(t).collect();
    if i < 0 || i as usize >= starts.len() {
        fail(&[
            b"Index ",
            &num(i),
            b" is out of bounds habibi (length ",
            &num(starts.len() as i64),
            b")",
        ]);
        return text(b"");
    }
    let a = starts[i as usize];
    let b = starts.get(i as usize + 1).copied().unwrap_or(t.len());
    text(&t[a..b])
}

fn pad(x: P, width: i64, fill: P, left: bool) -> P {
    let t = s(x);
    let n = rune_starts(t).count() as i64;
    let f = s(fill);
    let unit: &[u8] = if f.is_empty() {
        b" "
    } else {
        let mut it = rune_starts(f);
        it.next();
        &f[..it.next().unwrap_or(f.len())]
    };
    if width <= n || width > 1 << 24 {
        return text(t);
    }
    let mut out = Vec::new();
    if !left {
        out.extend_from_slice(t);
    }
    for _ in 0..width - n {
        out.extend_from_slice(unit);
    }
    if left {
        out.extend_from_slice(t);
    }
    text(&out)
}

#[no_mangle]
pub unsafe extern "C" fn hb_pad_left(x: P, w: i64, fill: P) -> P {
    pad(x, w, fill, true)
}
#[no_mangle]
pub unsafe extern "C" fn hb_pad_right(x: P, w: i64, fill: P) -> P {
    pad(x, w, fill, false)
}

#[no_mangle]
pub unsafe extern "C" fn hb_chr(cp: i64) -> P {
    let c = u32::try_from(cp)
        .ok()
        .and_then(char::from_u32)
        .unwrap_or('\u{FFFD}');
    let mut b = [0u8; 4];
    text(c.encode_utf8(&mut b).as_bytes())
}

#[no_mangle]
pub unsafe extern "C" fn hb_ord(x: P) -> i64 {
    match core::str::from_utf8(s(x))
        .ok()
        .and_then(|t| t.chars().next())
    {
        Some(c) => c as i64,
        None => {
            fail(&[b"ord needs a character habibi"]);
            0
        }
    }
}

// ------------------------------------------------------------- raw memory (for C)

#[no_mangle]
pub extern "C" fn hb_null_ptr() -> usize {
    0
}
#[no_mangle]
pub extern "C" fn hb_is_null(p: usize) -> u8 {
    (p == 0) as u8
}
#[no_mangle]
pub extern "C" fn hb_ptr_offset(p: usize, n: i64) -> usize {
    p.wrapping_add(n as usize)
}

#[no_mangle]
pub unsafe extern "C" fn hb_alloc_bytes(n: i64) -> usize {
    if !(0..=1 << 32).contains(&n) {
        fail(&[b"Cannot allocate ", &num(n), b" bytes habibi"]);
        return 0;
    }
    let p = os::calloc(1, n.max(1) as usize);
    if p.is_null() {
        fail(&[b"Out of memory habibi"]);
    }
    p as usize
}
#[no_mangle]
pub unsafe extern "C" fn hb_free_bytes(p: usize) {
    if p != 0 {
        os::free(p as *mut u8);
    }
}
#[no_mangle]
pub unsafe extern "C" fn hb_peek_byte(p: usize, off: i64) -> i64 {
    *(p.wrapping_add(off as usize) as *const u8) as i64
}
#[no_mangle]
pub unsafe extern "C" fn hb_peek_i32(p: usize, off: i64) -> i64 {
    core::ptr::read_unaligned(p.wrapping_add(off as usize) as *const i32) as i64
}
#[no_mangle]
pub unsafe extern "C" fn hb_peek_i64(p: usize, off: i64) -> i64 {
    core::ptr::read_unaligned(p.wrapping_add(off as usize) as *const i64)
}
#[no_mangle]
pub unsafe extern "C" fn hb_peek_f64(p: usize, off: i64) -> f64 {
    core::ptr::read_unaligned(p.wrapping_add(off as usize) as *const f64)
}
#[no_mangle]
pub unsafe extern "C" fn hb_poke_byte(p: usize, off: i64, v: i64) {
    *(p.wrapping_add(off as usize) as *mut u8) = v as u8
}
#[no_mangle]
pub unsafe extern "C" fn hb_poke_i32(p: usize, off: i64, v: i64) {
    core::ptr::write_unaligned(p.wrapping_add(off as usize) as *mut i32, v as i32)
}
#[no_mangle]
pub unsafe extern "C" fn hb_poke_i64(p: usize, off: i64, v: i64) {
    core::ptr::write_unaligned(p.wrapping_add(off as usize) as *mut i64, v)
}
#[no_mangle]
pub unsafe extern "C" fn hb_poke_f64(p: usize, off: i64, v: f64) {
    core::ptr::write_unaligned(p.wrapping_add(off as usize) as *mut f64, v)
}

#[no_mangle]
pub unsafe extern "C" fn hb_cstr_to_str(p: usize) -> P {
    if p == 0 {
        fail(&[b"cstrToStr got a null pointer habibi"]);
        return text(b"");
    }
    let q = p as *const u8;
    let mut n = 0;
    while *q.add(n) != 0 {
        n += 1;
    }
    text(core::slice::from_raw_parts(q, n))
}

#[no_mangle]
pub unsafe extern "C" fn hb_buf_from_str(x: P) -> usize {
    let t = s(x);
    let p = os::malloc(t.len() + 1);
    if p.is_null() {
        return 0;
    }
    core::ptr::copy_nonoverlapping(t.as_ptr(), p, t.len());
    *p.add(t.len()) = 0;
    p as usize
}

#[no_mangle]
pub unsafe extern "C" fn hb_str_from_buf(p: usize, n: i64) -> P {
    if p == 0 || n < 0 {
        fail(&[b"strFromBuf needs a pointer and a length habibi"]);
        return text(b"");
    }
    text(core::slice::from_raw_parts(p as *const u8, n as usize))
}

/// Add to slot `i` of an `[int]` under the list's lock; returns the new value.
#[no_mangle]
pub unsafe extern "C" fn hb_atomic_add(list: P, i: i64, delta: i64) -> i64 {
    if list.is_null() {
        out_of_bounds(i, 0);
        return 0;
    }
    lock(&(*list).lock);
    let n = (*list).len;
    if i < 0 || i as usize >= n {
        unlock(&(*list).lock);
        out_of_bounds(i, n);
        return 0;
    }
    let p = slot(list, i as usize);
    let a = &*(p as *const core::sync::atomic::AtomicI64);
    let v = a
        .load(core::sync::atomic::Ordering::SeqCst)
        .wrapping_add(delta);
    a.store(v, core::sync::atomic::Ordering::SeqCst);
    unlock(&(*list).lock);
    v
}

/// Compare-and-swap on slot `i` of an `[int]` under the list's lock: true if it held `old`.
#[no_mangle]
pub unsafe extern "C" fn hb_cas_int(list: P, i: i64, old: i64, new: i64) -> u8 {
    if list.is_null() {
        out_of_bounds(i, 0);
        return 0;
    }
    lock(&(*list).lock);
    let n = (*list).len;
    if i < 0 || i as usize >= n {
        unlock(&(*list).lock);
        out_of_bounds(i, n);
        return 0;
    }
    let p = slot(list, i as usize);
    let a = &*(p as *const core::sync::atomic::AtomicI64);
    let hit = a.load(core::sync::atomic::Ordering::SeqCst) == old;
    if hit {
        a.store(new, core::sync::atomic::Ordering::SeqCst);
    }
    unlock(&(*list).lock);
    hit as u8
}

/// Read slot `i` of an `[int]` under the list's lock.
#[no_mangle]
pub unsafe extern "C" fn hb_atomic_load(list: P, i: i64) -> i64 {
    hb_atomic_add(list, i, 0)
}

/// Write slot `i` of an `[int]` under the list's lock.
#[no_mangle]
pub unsafe extern "C" fn hb_atomic_store(list: P, i: i64, v: i64) {
    if list.is_null() {
        out_of_bounds(i, 0);
        return;
    }
    lock(&(*list).lock);
    let n = (*list).len;
    if i < 0 || i as usize >= n {
        unlock(&(*list).lock);
        out_of_bounds(i, n);
        return;
    }
    (*(slot(list, i as usize) as *const core::sync::atomic::AtomicI64))
        .store(v, core::sync::atomic::Ordering::SeqCst);
    unlock(&(*list).lock);
}

/// Let another thread run.
#[no_mangle]
pub extern "C" fn hb_yield() {
    os::yield_now();
}

/// Wait a little longer each time `spins` goes up: yield first (cheap, keeps latency low), then
/// short sleeps, then 1 ms sleeps so a long wait does not burn a core.
#[no_mangle]
pub extern "C" fn hb_backoff(spins: i64) {
    if spins < 64 {
        os::yield_now();
    } else if spins < 256 {
        os::sleep_us(30);
    } else {
        os::sleep_us(1000);
    }
}

/// Online processors, or 0 when unknown.
#[no_mangle]
pub extern "C" fn hb_cpu_count() -> i64 {
    os::cpu_count()
}

// --------------------------------------------------------------- files (and more)

#[cfg(unix)]
#[allow(
    clashing_extern_declarations,
    unknown_lints,
    suspicious_runtime_symbol_definitions
)]
mod sys {
    use core::ffi::c_void;
    extern "C" {
        pub fn open(path: *const u8, flags: i32, ...) -> i32;
        pub fn close(fd: i32) -> i32;
        pub fn read(fd: i32, buf: *mut u8, n: usize) -> isize;
        pub fn write(fd: i32, buf: *const u8, n: usize) -> isize;
        pub fn lseek(fd: i32, off: i64, whence: i32) -> i64;
        pub fn access(path: *const u8, mode: i32) -> i32;
        pub fn unlink(path: *const u8) -> i32;
        pub fn mkdir(path: *const u8, mode: u32) -> i32;
        pub fn opendir(path: *const u8) -> *mut c_void;
        pub fn readdir(d: *mut c_void) -> *const u8;
        pub fn closedir(d: *mut c_void) -> i32;
        pub fn system(cmd: *const u8) -> i32;
        pub fn popen(cmd: *const u8, mode: *const u8) -> *mut c_void;
        pub fn pclose(f: *mut c_void) -> i32;
        pub fn fread(buf: *mut u8, size: usize, n: usize, f: *mut c_void) -> usize;
        pub fn fflush(f: *mut c_void) -> i32;
        pub fn socket(domain: i32, ty: i32, proto: i32) -> i32;
        pub fn connect(fd: i32, addr: *const u8, len: u32) -> i32;
        pub fn gethostbyname(name: *const u8) -> *const u8;
        pub fn clock_gettime(id: i32, ts: *mut [i64; 2]) -> i32;
    }
    #[cfg(target_os = "linux")]
    extern "C" {
        pub fn __errno_location() -> *mut i32;
    }
    #[cfg(not(target_os = "linux"))]
    extern "C" {
        pub fn __error() -> *mut i32;
    }
    pub fn errno() -> i32 {
        #[cfg(target_os = "linux")]
        unsafe {
            *__errno_location()
        }
        #[cfg(not(target_os = "linux"))]
        unsafe {
            *__error()
        }
    }
    #[cfg(target_os = "linux")]
    pub const O_WRONLY_CREAT_TRUNC: i32 = 1 | 0o100 | 0o1000;
    #[cfg(target_os = "linux")]
    pub const O_WRONLY_CREAT_APPEND: i32 = 1 | 0o100 | 0o2000;
    #[cfg(not(target_os = "linux"))]
    pub const O_WRONLY_CREAT_TRUNC: i32 = 1 | 0x200 | 0x400;
    #[cfg(not(target_os = "linux"))]
    pub const O_WRONLY_CREAT_APPEND: i32 = 1 | 0x200 | 0x8;
    /// Offset of `d_name` in `struct dirent` for the 64-bit ABIs.
    #[cfg(target_os = "linux")]
    pub const D_NAME: usize = 19;
    #[cfg(target_os = "macos")]
    pub const D_NAME: usize = 21;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub const D_NAME: usize = 24;
}

#[cfg(unix)]
fn why() -> &'static [u8] {
    match sys::errno() {
        2 => b"no such file or directory",
        13 => b"permission denied",
        17 => b"already exists",
        20 => b"not a directory",
        21 => b"is a directory",
        98 | 48 => b"address already in use",
        111 | 61 => b"connection refused",
        110 | 60 => b"timed out",
        _ => b"the system said no",
    }
}

#[cfg(unix)]
fn cstr_len(p: *const u8) -> usize {
    let mut n = 0;
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
    }
    n
}

#[cfg(unix)]
unsafe fn slurp(fd: i32) -> Vec<u8> {
    let mut all = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = sys::read(fd, buf.as_mut_ptr(), buf.len());
        if n <= 0 {
            break;
        }
        all.extend_from_slice(&buf[..n as usize]);
    }
    all
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_read_file(path: P) -> P {
    let fd = sys::open(cname(path).as_ptr(), 0, 0);
    if fd < 0 {
        fail(&[b"Cannot read '", s(path), b"': ", why()]);
        return text(b"");
    }
    let data = slurp(fd);
    sys::close(fd);
    text(&data)
}

#[cfg(unix)]
unsafe fn put(path: P, data: P, flags: i32) {
    let fd = sys::open(cname(path).as_ptr(), flags, 0o644);
    if fd < 0 {
        fail(&[b"Cannot write '", s(path), b"': ", why()]);
        return;
    }
    let mut d = s(data);
    while !d.is_empty() {
        let n = sys::write(fd, d.as_ptr(), d.len());
        if n <= 0 {
            fail(&[b"Cannot write '", s(path), b"': ", why()]);
            break;
        }
        d = &d[n as usize..];
    }
    sys::close(fd);
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_write_file(path: P, data: P) {
    put(path, data, sys::O_WRONLY_CREAT_TRUNC)
}
#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_append_file(path: P, data: P) {
    put(path, data, sys::O_WRONLY_CREAT_APPEND)
}
#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_file_exists(path: P) -> u8 {
    (sys::access(cname(path).as_ptr(), 0) == 0) as u8
}
#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_file_size(path: P) -> i64 {
    let fd = sys::open(cname(path).as_ptr(), 0, 0);
    if fd < 0 {
        fail(&[b"Cannot stat '", s(path), b"': ", why()]);
        return 0;
    }
    let n = sys::lseek(fd, 0, 2);
    sys::close(fd);
    n
}
#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_delete_file(path: P) {
    if sys::unlink(cname(path).as_ptr()) != 0 {
        fail(&[b"Cannot delete '", s(path), b"': ", why()]);
    }
}
#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_make_dir(path: P) {
    if sys::mkdir(cname(path).as_ptr(), 0o755) != 0 {
        fail(&[b"Cannot create folder '", s(path), b"': ", why()]);
    }
}
#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_list_dir(path: P) -> P {
    let list = hb_alloc_list(1);
    let d = sys::opendir(cname(path).as_ptr());
    if d.is_null() {
        fail(&[b"Cannot list '", s(path), b"': ", why()]);
        return list;
    }
    let mut names: Vec<Vec<u8>> = Vec::new();
    loop {
        let e = sys::readdir(d);
        if e.is_null() {
            break;
        }
        let name = e.add(sys::D_NAME);
        let n = core::slice::from_raw_parts(name, cstr_len(name));
        if n != b"." && n != b".." {
            names.push(n.to_vec());
        }
    }
    sys::closedir(d);
    names.sort();
    for n in names {
        hb_push(list, text(&n) as usize);
    }
    list
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_exec(cmd: P) -> i64 {
    let _blocking = crate::sched::BlockGuard::new();
    sys::fflush(core::ptr::null_mut());
    let st = sys::system(cname(cmd).as_ptr());
    if st == -1 {
        fail(&[b"Cannot run '", s(cmd), b"'"]);
        return -1;
    }
    ((st >> 8) & 0xff) as i64
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_capture(cmd: P) -> P {
    sys::fflush(core::ptr::null_mut());
    let f = sys::popen(cname(cmd).as_ptr(), b"r\0".as_ptr());
    if f.is_null() {
        fail(&[b"Cannot run '", s(cmd), b"'"]);
        return text(b"");
    }
    let mut all = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = sys::fread(buf.as_mut_ptr(), 1, buf.len(), f);
        if n == 0 {
            break;
        }
        all.extend_from_slice(&buf[..n]);
    }
    sys::pclose(f);
    text(&all)
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_now_ms() -> i64 {
    let mut t = [0i64; 2];
    sys::clock_gettime(0, &mut t);
    t[0] * 1000 + t[1] / 1_000_000
}
#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_monotonic_ms() -> i64 {
    let mut t = [0i64; 2];
    sys::clock_gettime(1, &mut t);
    t[0] * 1000 + t[1] / 1_000_000
}

// ---- sockets

#[cfg(unix)]
unsafe fn resolve(host: &[u8]) -> Option<[u8; 4]> {
    let t = core::str::from_utf8(host).ok()?;
    if t == "localhost" {
        return Some([127, 0, 0, 1]);
    }
    let mut ip = [0u8; 4];
    let parts: Vec<&str> = t.split('.').collect();
    if parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok()) {
        for (i, p) in parts.iter().enumerate() {
            ip[i] = p.parse().ok()?;
        }
        return Some(ip);
    }
    // struct hostent { char* name; char** aliases; int type; int length; char** addrs; }
    let mut name = host.to_vec();
    name.push(0);
    let h = sys::gethostbyname(name.as_ptr());
    if h.is_null() || *(h.add(16) as *const i32) != 2 {
        return None;
    }
    let addrs = *(h.add(24) as *const *const *const u8);
    if addrs.is_null() || (*addrs).is_null() {
        return None;
    }
    core::ptr::copy_nonoverlapping(*addrs, ip.as_mut_ptr(), 4);
    Some(ip)
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_tcp_connect(host: P, port: i64) -> i64 {
    let Some(ip) = resolve(s(host)) else {
        fail(&[b"Cannot find host '", s(host), b"'"]);
        return -1;
    };
    let fd = sys::socket(2, 1, 0);
    if fd < 0 {
        fail(&[b"Cannot open a socket: ", why()]);
        return -1;
    }
    let mut a = [0u8; 16];
    #[cfg(target_os = "linux")]
    {
        a[0] = 2;
    }
    #[cfg(not(target_os = "linux"))]
    {
        a[0] = 16;
        a[1] = 2;
    }
    a[2..4].copy_from_slice(&(port as u16).to_be_bytes());
    a[4..8].copy_from_slice(&ip);
    if sys::connect(fd, a.as_ptr(), 16) != 0 {
        let reason = why();
        sys::close(fd);
        fail(&[
            b"Cannot connect to ",
            s(host),
            b":",
            &num(port),
            b": ",
            reason,
        ]);
        return -1;
    }
    fd as i64
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_tcp_listen(port: i64) -> i64 {
    match os::tcp_listen(port as u16) {
        Some((fd, _)) => fd as i64,
        None => {
            fail(&[b"Cannot listen on port ", &num(port), b": ", why()]);
            -1
        }
    }
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_tcp_accept(fd: i64) -> i64 {
    let c = os::tcp_accept(fd as i32);
    if c < 0 {
        fail(&[b"accept failed: ", why()]);
    }
    c as i64
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_fd_read(fd: i64, max: i64) -> P {
    let mut buf = vec![0u8; max.clamp(1, 1 << 20) as usize];
    let n = sys::read(fd as i32, buf.as_mut_ptr(), buf.len());
    if n < 0 {
        fail(&[b"read failed: ", why()]);
        return text(b"");
    }
    text(&buf[..n as usize])
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_fd_write(fd: i64, data: P) -> i64 {
    let mut d = s(data);
    let total = d.len();
    while !d.is_empty() {
        let n = sys::write(fd as i32, d.as_ptr(), d.len());
        if n <= 0 {
            fail(&[b"write failed: ", why()]);
            return (total - d.len()) as i64;
        }
        d = &d[n as usize..];
    }
    total as i64
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn hb_fd_close(fd: i64) {
    os::fd_close(fd as i32);
}

// ---- Windows: the portable parts above work; these need kernel32 and are not written yet.

#[cfg(not(unix))]
mod unsupported {
    use super::*;
    fn no(what: &[u8]) {
        fail(&[what, b" is not available on this platform yet habibi"]);
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_read_file(_: P) -> P {
        no(b"readFile");
        text(b"")
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_write_file(_: P, _: P) {
        no(b"writeFile")
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_append_file(_: P, _: P) {
        no(b"appendFile")
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_file_exists(_: P) -> u8 {
        0
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_file_size(_: P) -> i64 {
        no(b"fileSize");
        0
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_delete_file(_: P) {
        no(b"deleteFile")
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_make_dir(_: P) {
        no(b"makeDir")
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_list_dir(_: P) -> P {
        no(b"listDir");
        hb_alloc_list(1)
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_exec(_: P) -> i64 {
        no(b"exec");
        -1
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_capture(_: P) -> P {
        no(b"capture");
        text(b"")
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_now_ms() -> i64 {
        0
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_monotonic_ms() -> i64 {
        0
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_tcp_connect(_: P, _: i64) -> i64 {
        no(b"tcpConnect");
        -1
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_tcp_listen(_: i64) -> i64 {
        no(b"tcpListen");
        -1
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_tcp_accept(_: i64) -> i64 {
        no(b"tcpAccept");
        -1
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_fd_read(_: i64, _: i64) -> P {
        no(b"fdRead");
        text(b"")
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_fd_write(_: i64, _: P) -> i64 {
        no(b"fdWrite");
        0
    }
    #[no_mangle]
    pub unsafe extern "C" fn hb_fd_close(_: i64) {}
}

// ------------------------------------------------------------- list operations
//
// Lists hold 8-byte words. `kind` says how to compare them: 0 = int/bool, 1 = float, 2 = text.

unsafe fn word_cmp(a: usize, b: usize, kind: i64) -> core::cmp::Ordering {
    match kind {
        1 => f64::from_bits(a as u64)
            .partial_cmp(&f64::from_bits(b as u64))
            .unwrap_or(core::cmp::Ordering::Equal),
        2 => s(a as P).cmp(s(b as P)),
        _ => (a as i64).cmp(&(b as i64)),
    }
}

unsafe fn word_eq(a: usize, b: usize, kind: i64) -> bool {
    match kind {
        1 => f64::from_bits(a as u64) == f64::from_bits(b as u64),
        _ => word_cmp(a, b, kind) == core::cmp::Ordering::Equal,
    }
}

/// Remove slot `i`, handing its reference to the caller. Returns the raw word.
unsafe fn take(x: P, i: i64) -> usize {
    if x.is_null() {
        out_of_bounds(i, 0);
        return 0;
    }
    lock(&(*x).lock);
    let n = (*x).len;
    if i < 0 || i as usize >= n {
        unlock(&(*x).lock);
        out_of_bounds(i, n);
        return 0;
    }
    let i = i as usize;
    let v = rd(x, i);
    let e = esz(x);
    core::ptr::copy(
        (*x).data.add((i + 1) * e),
        (*x).data.add(i * e),
        (n - i - 1) * e,
    );
    (*x).len = n - 1;
    unlock(&(*x).lock);
    v
}

#[no_mangle]
pub unsafe extern "C" fn hb_list_remove_at(x: P, i: i64) -> usize {
    take(x, i)
}
#[no_mangle]
pub unsafe extern "C" fn hb_list_remove_at_f(x: P, i: i64) -> f64 {
    f64::from_bits(take(x, i) as u64)
}
#[no_mangle]
pub unsafe extern "C" fn hb_list_pop(x: P) -> usize {
    let n = hb_len(x);
    if n == 0 {
        fail(&[b"Cannot pop from an empty list habibi"]);
        return 0;
    }
    take(x, n - 1)
}
#[no_mangle]
pub unsafe extern "C" fn hb_list_pop_f(x: P) -> f64 {
    f64::from_bits(hb_list_pop(x) as u64)
}

unsafe fn insert_word(x: P, i: i64, v: usize) {
    if x.is_null() {
        out_of_bounds(i, 0);
        return;
    }
    lock(&(*x).lock);
    let n = (*x).len;
    if i < 0 || i as usize > n {
        unlock(&(*x).lock);
        out_of_bounds(i, n);
        return;
    }
    let i = i as usize;
    let e = esz(x);
    grow(x, n + 1, e);
    core::ptr::copy(
        (*x).data.add(i * e),
        (*x).data.add((i + 1) * e),
        (n - i) * e,
    );
    wr(x, i, v);
    (*x).len = n + 1;
    unlock(&(*x).lock);
}

#[no_mangle]
pub unsafe extern "C" fn hb_list_insert(x: P, i: i64, v: usize) {
    insert_word(x, i, v)
}
#[no_mangle]
pub unsafe extern "C" fn hb_list_insert_ref(x: P, i: i64, v: P) {
    publish(x, v);
    hb_note_store(x, v);
    insert_word(x, i, hb_retain(v) as usize)
}
#[no_mangle]
pub unsafe extern "C" fn hb_list_insert_f(x: P, i: i64, v: f64) {
    insert_word(x, i, v.to_bits() as usize)
}

#[no_mangle]
pub unsafe extern "C" fn hb_list_clear(x: P) {
    if x.is_null() {
        return;
    }
    lock(&(*x).lock);
    let n = (*x).len;
    let managed = (*x).managed != 0;
    let old: Vec<usize> = if managed {
        (0..n).map(|i| *slot(x, i)).collect()
    } else {
        Vec::new()
    };
    (*x).len = 0;
    unlock(&(*x).lock);
    for v in old {
        hb_release(v as P);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_list_reverse(x: P) {
    if x.is_null() {
        return;
    }
    lock(&(*x).lock);
    if esz(x) == 1 {
        core::slice::from_raw_parts_mut((*x).data, (*x).len).reverse();
    } else {
        core::slice::from_raw_parts_mut(slot(x, 0), (*x).len).reverse();
    }
    unlock(&(*x).lock);
}

#[no_mangle]
pub unsafe extern "C" fn hb_list_sort(x: P, kind: i64) {
    if x.is_null() {
        return;
    }
    lock(&(*x).lock);
    if esz(x) == 1 {
        core::slice::from_raw_parts_mut((*x).data, (*x).len).sort_unstable();
    } else {
        core::slice::from_raw_parts_mut(slot(x, 0), (*x).len)
            .sort_by(|a, b| word_cmp(*a, *b, kind));
    }
    unlock(&(*x).lock);
}

#[no_mangle]
pub unsafe extern "C" fn hb_list_extend(x: P, other: P) {
    if x.is_null() || other.is_null() {
        return;
    }
    // Snapshot first so `extend(l, l)` and concurrent writers cannot deadlock.
    lock(&(*other).lock);
    let items: Vec<usize> = (0..(*other).len).map(|i| rd(other, i)).collect();
    unlock(&(*other).lock);
    let managed = (*other).managed != 0;
    lock(&(*x).lock);
    let n = (*x).len;
    grow(x, n + items.len(), esz(x));
    for (k, v) in items.iter().enumerate() {
        if managed && *v != 0 {
            rc_inc(*v as P);
        }
        wr(x, n + k, *v);
    }
    (*x).len = n + items.len();
    unlock(&(*x).lock);
    if managed {
        for v in &items {
            hb_note_store(x, *v as P);
        }
    }
}

unsafe fn find_word(x: P, v: usize, kind: i64) -> i64 {
    if x.is_null() {
        return -1;
    }
    lock(&(*x).lock);
    let mut at = -1;
    for i in 0..(*x).len {
        if word_eq(rd(x, i), v, kind) {
            at = i as i64;
            break;
        }
    }
    unlock(&(*x).lock);
    at
}

#[no_mangle]
pub unsafe extern "C" fn hb_list_index_of(x: P, v: usize, kind: i64) -> i64 {
    find_word(x, v, kind)
}
#[no_mangle]
pub unsafe extern "C" fn hb_list_index_of_f(x: P, v: f64, kind: i64) -> i64 {
    find_word(x, v.to_bits() as usize, kind)
}

// ------------------------------------------------------------------------- maps
//
// A map is a record of three lists: keys, values and a hash index. Keys are ints (kind 0) or
// text (kind 1). Entries stay in insertion order; deleting swaps the last entry into the hole.
// The index is an open-addressing table of `position + 1` (0 = empty) kept at most half full,
// stored in a list so that the cycle collector frees it like everything else.

unsafe fn parts(m: P) -> (P, P, P) {
    (*slot(m, 0) as P, *slot(m, 1) as P, *slot(m, 2) as P)
}

fn hash_word(k: usize, kind: i64) -> usize {
    if kind == 1 {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in s(k as P) {
            h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
        }
        h as usize
    } else {
        let mut x = k as u64;
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51afd7ed558ccd);
        x ^= x >> 33;
        x as usize
    }
}

unsafe fn key_eq(a: usize, b: usize, kind: i64) -> bool {
    if kind == 1 {
        s(a as P) == s(b as P)
    } else {
        a == b
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_map_new(key_text: u32, vals_managed: u32) -> P {
    let m = hb_alloc_record(3, 0b111);
    *slot(m, 0) = hb_alloc_list(key_text) as usize;
    *slot(m, 1) = hb_alloc_list(vals_managed) as usize;
    *slot(m, 2) = hb_alloc_list(0) as usize;
    m
}

unsafe fn rebuild(m: P, kind: i64) {
    let (keys, _, index) = parts(m);
    let n = (*keys).len;
    let mut size = 8;
    while size < n * 2 + 2 {
        size *= 2;
    }
    grow(index, size, 8);
    core::ptr::write_bytes((*index).data, 0, size * 8);
    (*index).len = size;
    for pos in 0..n {
        let mut at = hash_word(*slot(keys, pos), kind) & (size - 1);
        while *slot(index, at) != 0 {
            at = (at + 1) & (size - 1);
        }
        *slot(index, at) = pos + 1;
    }
}

unsafe fn find(m: P, key: usize, kind: i64) -> Option<usize> {
    let (keys, _, index) = parts(m);
    let size = (*index).len;
    if size == 0 {
        return None;
    }
    let mut at = hash_word(key, kind) & (size - 1);
    loop {
        let e = *slot(index, at);
        if e == 0 {
            return None;
        }
        if key_eq(*slot(keys, e - 1), key, kind) {
            return Some(e - 1);
        }
        at = (at + 1) & (size - 1);
    }
}

unsafe fn describe_key(key: usize, kind: i64) -> Vec<u8> {
    if kind == 1 {
        s(key as P).to_vec()
    } else {
        num(key as i64)
    }
}

unsafe fn map_get(m: P, key: usize, kind: i64, retain: u32) -> usize {
    if m.is_null() {
        fail(&[b"This map is NothingHabibi"]);
        return 0;
    }
    lock(&(*m).lock);
    let r = match find(m, key, kind) {
        Some(pos) => {
            let (_, vals, _) = parts(m);
            let v = rd(vals, pos);
            if retain != 0 && v != 0 {
                rc_inc(v as P);
            }
            Some(v)
        }
        None => None,
    };
    unlock(&(*m).lock);
    match r {
        Some(v) => v,
        None => {
            fail(&[
                b"Key '",
                &describe_key(key, kind),
                b"' is not in the map habibi",
            ]);
            0
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_map_get(m: P, key: usize, kind: i64, retain: u32) -> usize {
    map_get(m, key, kind, retain)
}
#[no_mangle]
pub unsafe extern "C" fn hb_map_get_f(m: P, key: usize, kind: i64) -> f64 {
    f64::from_bits(map_get(m, key, kind, 0) as u64)
}

/// `val` is already owned by the map when this returns (callers retain managed values first).
unsafe fn map_put(m: P, key: usize, kind: i64, val: usize) {
    if m.is_null() {
        fail(&[b"This map is NothingHabibi"]);
        return;
    }
    lock(&(*m).lock);
    let (keys, vals, index) = parts(m);
    if let Some(pos) = find(m, key, kind) {
        let old = rd(vals, pos);
        wr(vals, pos, val);
        let managed = (*vals).managed != 0;
        unlock(&(*m).lock);
        if managed {
            hb_release(old as P);
        }
        return;
    }
    if kind == 1 {
        hb_retain(key as P);
    }
    hb_push(keys, key);
    hb_push(vals, val);
    let n = (*keys).len;
    if n * 2 > (*index).len {
        rebuild(m, kind);
    } else {
        let size = (*index).len;
        let mut at = hash_word(key, kind) & (size - 1);
        while *slot(index, at) != 0 {
            at = (at + 1) & (size - 1);
        }
        *slot(index, at) = n;
    }
    unlock(&(*m).lock);
}

#[no_mangle]
pub unsafe extern "C" fn hb_map_set(m: P, key: usize, kind: i64, v: usize) {
    map_put(m, key, kind, v)
}
#[no_mangle]
pub unsafe extern "C" fn hb_map_set_ref(m: P, key: usize, kind: i64, v: P) {
    publish(m, v);
    hb_note_store(m, v);
    map_put(m, key, kind, hb_retain(v) as usize)
}
#[no_mangle]
pub unsafe extern "C" fn hb_map_set_f(m: P, key: usize, kind: i64, v: f64) {
    map_put(m, key, kind, v.to_bits() as usize)
}

#[no_mangle]
pub unsafe extern "C" fn hb_map_has(m: P, key: usize, kind: i64) -> u8 {
    if m.is_null() {
        return 0;
    }
    lock(&(*m).lock);
    let r = find(m, key, kind).is_some();
    unlock(&(*m).lock);
    r as u8
}

#[no_mangle]
pub unsafe extern "C" fn hb_map_len(m: P) -> i64 {
    if m.is_null() {
        return 0;
    }
    lock(&(*m).lock);
    let n = (*parts(m).0).len as i64;
    unlock(&(*m).lock);
    n
}

#[no_mangle]
pub unsafe extern "C" fn hb_map_del(m: P, key: usize, kind: i64) {
    if m.is_null() {
        return;
    }
    lock(&(*m).lock);
    let (keys, vals, _) = parts(m);
    let Some(pos) = find(m, key, kind) else {
        unlock(&(*m).lock);
        return;
    };
    let (old_k, old_v) = (*slot(keys, pos), rd(vals, pos));
    let last = (*keys).len - 1;
    *slot(keys, pos) = *slot(keys, last);
    wr(vals, pos, rd(vals, last));
    (*keys).len = last;
    (*vals).len = last;
    rebuild(m, kind);
    let (km, vm) = ((*keys).managed != 0, (*vals).managed != 0);
    unlock(&(*m).lock);
    if km {
        hb_release(old_k as P);
    }
    if vm {
        hb_release(old_v as P);
    }
}

unsafe fn copy_list(src: P) -> P {
    let out = hb_alloc_list(list_mode(src));
    for i in 0..(*src).len {
        let v = rd(src, i);
        if (*src).managed != 0 && v != 0 {
            rc_inc(v as P);
        }
        hb_push(out, v);
    }
    out
}

#[no_mangle]
pub unsafe extern "C" fn hb_map_keys(m: P) -> P {
    if m.is_null() {
        return hb_alloc_list(0);
    }
    lock(&(*m).lock);
    let r = copy_list(parts(m).0);
    unlock(&(*m).lock);
    r
}

#[no_mangle]
pub unsafe extern "C" fn hb_map_values(m: P) -> P {
    if m.is_null() {
        return hb_alloc_list(0);
    }
    lock(&(*m).lock);
    let r = copy_list(parts(m).1);
    unlock(&(*m).lock);
    r
}

#[no_mangle]
pub extern "C" fn hb_int_to_float(x: i64) -> f64 {
    x as f64
}
