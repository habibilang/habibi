//! Habibi++ runtime: `#![no_std]`, pure Rust, pure Rust.
//!
//! It needs only the OS's own C library (libc / kernel32 / libSystem) for memory,
//! threads and I/O, which `habibi-link` imports dynamically. Every export is
//! `extern "C"` and named `hb_*`, so generated code and the runtime share one ABI.
#![no_std]
#![allow(clippy::missing_safety_doc)]

extern crate alloc;

pub mod os;
mod sched;
mod stdlib;
pub use sched::*;
pub use stdlib::*;

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering::*};

pub const KIND_STR: u8 = 0;
pub const KIND_REC: u8 = 1;
pub const KIND_LIST: u8 = 2;

/// Every heap value. `data` holds string bytes (NUL-terminated) or `usize` slots.
#[repr(C)]
pub struct Obj {
    rc: AtomicUsize,
    kind: u8,
    /// Lists: 1 when elements are managed. Records/strings: 1 when the payload is inline.
    managed: u8,
    lock: AtomicBool,
    /// bit 0: cycle-collector mark, bit 1: task thread running.
    flags: u8,
    /// Position in the cycle collector's registry.
    reg_idx: u32,
    /// Records: bit i set when slot i owns a managed pointer.
    mask: u64,
    len: usize,
    cap: usize,
    data: *mut u8,
}
const F_MARK: u8 = 1;
const F_RUNNING: u8 = 2;
/// Lists of bool keep one byte per element.
const F_BYTES: u8 = 4;
/// Reachable from a task other than the one that made it: accesses must lock.
pub const F_SHARED: u8 = 8;
/// A task record.
const F_TASK: u8 = 16;
/// Somebody awaited this task, so whatever error it ended with has been seen.
const F_OBSERVED: u8 = 32;

unsafe fn flag_set(p: P, bit: u8) {
    (*(core::ptr::addr_of_mut!((*p).flags) as *const core::sync::atomic::AtomicU8))
        .fetch_or(bit, Relaxed);
}
unsafe fn flag_clear(p: P, bit: u8) {
    (*(core::ptr::addr_of_mut!((*p).flags) as *const core::sync::atomic::AtomicU8))
        .fetch_and(!bit, Relaxed);
}

/// Mark `x` and everything it owns as shared between tasks (each object once).
pub(crate) unsafe fn mark_shared(x: P) {
    if x.is_null() || (*x).kind == KIND_STR || (*x).flags & F_SHARED != 0 {
        return;
    }
    let mut stack: Vec<P> = Vec::new();
    flag_set(x, F_SHARED);
    stack.push(x);
    while let Some(o) = stack.pop() {
        for i in 0..(*o).len {
            if owns(o, i) {
                let c = *slot(o, i) as P;
                if !c.is_null() && (*c).kind != KIND_STR && (*c).flags & F_SHARED == 0 {
                    flag_set(c, F_SHARED);
                    stack.push(c);
                }
            }
        }
    }
}

/// A managed value is being stored into `x`: it becomes shared too if `x` is.
pub(crate) unsafe fn publish(x: P, v: P) {
    if !x.is_null() && (*x).flags & F_SHARED != 0 {
        mark_shared(v);
    }
}

/// Lock a list for one access, unless no other task can see it.
#[inline(always)]
unsafe fn lock_obj(x: P) -> bool {
    if single() || (*x).flags & F_SHARED == 0 {
        return false;
    }
    lock(&(*x).lock);
    true
}
#[inline(always)]
unsafe fn unlock_obj(x: P, locked: bool) {
    if locked {
        unlock(&(*x).lock);
    }
}

/// Where generated code finds a heap object's length and data pointer (see `habibi_ir::lir::obj`).
pub const OBJ_LEN_OFFSET: usize = core::mem::offset_of!(Obj, len);
pub const OBJ_CAP_OFFSET: usize = core::mem::offset_of!(Obj, cap);
pub const OBJ_DATA_OFFSET: usize = core::mem::offset_of!(Obj, data);
pub const OBJ_FLAGS_OFFSET: usize = core::mem::offset_of!(Obj, flags);
pub const OBJ_HEADER_SIZE: usize = core::mem::size_of::<Obj>();

pub type P = *mut Obj;

static LIVE: AtomicI64 = AtomicI64::new(0);
static ACTIVE_TASKS: AtomicUsize = AtomicUsize::new(0);
static REG_LOCK: AtomicBool = AtomicBool::new(false);
static mut REGISTRY: Vec<usize> = Vec::new();
static GC_THRESHOLD: AtomicI64 = AtomicI64::new(2000);

/// True while no task thread exists. Then nothing can race with us, so locks are skipped and
/// reference counts use plain loads and stores. (`ACTIVE_TASKS` only drops back to zero after the
/// task's thread was joined, and tasks are only spawned from outside any lock.)
#[inline(always)]
fn single() -> bool {
    ACTIVE_TASKS.load(Relaxed) == 0
}

#[inline(always)]
unsafe fn rc_inc(x: P) {
    if single() {
        let v = (*x).rc.load(Relaxed);
        (*x).rc.store(v + 1, Relaxed);
    } else {
        (*x).rc.fetch_add(1, Relaxed);
    }
}

/// Drop one reference; true when it was the last.
#[inline(always)]
unsafe fn rc_dec(x: P) -> bool {
    if single() {
        let v = (*x).rc.load(Relaxed);
        (*x).rc.store(v - 1, Relaxed);
        v == 1
    } else {
        (*x).rc.fetch_sub(1, AcqRel) == 1
    }
}

#[inline(always)]
fn lock(l: &AtomicBool) {
    if single() {
        return;
    }
    while l
        .compare_exchange_weak(false, true, Acquire, Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
}
fn unlock(l: &AtomicBool) {
    l.store(false, Release);
}

/// Dead registry entries are zeroed rather than swap-removed (that would touch another, probably
/// cold, object on every free) and squeezed out once they are half of the table.
static mut DEAD: usize = 0;
const NOREG: u32 = u32::MAX;

unsafe fn reg_one(o: P) {
    (*o).reg_idx = registry().len() as u32;
    registry().push(o as usize);
}

/// Register `x` and everything reachable from it, so that whatever a registered object points
/// to is registered too (a cycle needs at least one store into an existing object, and every
/// object on the cycle is reachable from that one).
pub(crate) unsafe fn register_closure(x: P) {
    if x.is_null() || (*x).reg_idx != NOREG {
        return;
    }
    lock(&REG_LOCK);
    if (*x).reg_idx == NOREG {
        let mut stack: Vec<P> = Vec::new();
        reg_one(x);
        stack.push(x);
        while let Some(o) = stack.pop() {
            for i in 0..(*o).len {
                if owns(o, i) {
                    let c = *slot(o, i) as P;
                    if !c.is_null() && (*c).reg_idx == NOREG {
                        reg_one(c);
                        stack.push(c);
                    }
                }
            }
        }
    }
    unlock(&REG_LOCK);
}

/// Called after a managed value `v` is stored into the existing object `o`.
#[no_mangle]
pub unsafe extern "C" fn hb_note_store(o: P, v: P) {
    register_closure(o);
    register_closure(v);
}
static mut COLLECTING: bool = false;

unsafe fn compact_registry() {
    let r = registry();
    let mut w = 0;
    for i in 0..r.len() {
        let o = r[i];
        if o != 0 {
            (*(o as P)).reg_idx = w as u32;
            r[w] = o;
            w += 1;
        }
    }
    r.truncate(w);
    DEAD = 0;
}

unsafe fn registry() -> &'static mut Vec<usize> {
    &mut *core::ptr::addr_of_mut!(REGISTRY)
}

#[inline(always)]
fn live_add(d: i64) {
    if single() {
        LIVE.store(LIVE.load(Relaxed) + d, Relaxed);
    } else {
        LIVE.fetch_add(d, Relaxed);
    }
}

unsafe fn new_obj(kind: u8) -> P {
    new_obj_with(kind, 0)
}

// Small objects come from size-class free lists (16-byte classes up to 512 bytes), which beat
// malloc/free for the many short-lived records, strings and lists a program makes. Blocks are
// never returned to the system, only reused.
const POOL_MAX: usize = 512;
static mut POOL: [usize; POOL_MAX / 16 + 1] = [0; POOL_MAX / 16 + 1];
static mut CHUNK_CUR: usize = 0;
static mut CHUNK_END: usize = 0;
static POOL_LOCK: AtomicBool = AtomicBool::new(false);

unsafe fn pool_alloc(size: usize) -> *mut u8 {
    if size > POOL_MAX {
        return os::calloc(1, size);
    }
    let c = (size + 15) / 16;
    let bytes = c * 16;
    lock(&POOL_LOCK);
    let pool = &mut *core::ptr::addr_of_mut!(POOL);
    let head = *pool.get_unchecked(c);
    let p = if head != 0 {
        *pool.get_unchecked_mut(c) = *(head as *const usize);
        head as *mut u8
    } else {
        if CHUNK_CUR + bytes > CHUNK_END {
            let chunk = os::malloc(1 << 16);
            if chunk.is_null() {
                unlock(&POOL_LOCK);
                return core::ptr::null_mut();
            }
            CHUNK_CUR = chunk as usize;
            CHUNK_END = CHUNK_CUR + (1 << 16);
        }
        let p = CHUNK_CUR as *mut u8;
        CHUNK_CUR += bytes;
        p
    };
    unlock(&POOL_LOCK);
    // Volatile word stores: a plain loop would be turned back into a `memset` call.
    let w = p as *mut u64;
    for i in 0..bytes / 8 {
        core::ptr::write_volatile(w.add(i), 0);
    }
    p
}

unsafe fn pool_free(p: *mut u8, size: usize) {
    if size > POOL_MAX {
        os::free(p);
        return;
    }
    let c = (size + 15) / 16;
    lock(&POOL_LOCK);
    let pool = &mut *core::ptr::addr_of_mut!(POOL);
    *(p as *mut usize) = *pool.get_unchecked(c);
    *pool.get_unchecked_mut(c) = p as usize;
    unlock(&POOL_LOCK);
}

/// A zeroed object with `extra` bytes after the header.
unsafe fn new_obj_with(kind: u8, extra: usize) -> P {
    let p = pool_alloc(core::mem::size_of::<Obj>() + extra) as P;
    if p.is_null() {
        os::write_stderr(b"out of memory habibi\n");
        os::exit(70);
    }
    (*p).rc = AtomicUsize::new(1);
    (*p).kind = kind;
    // Records and lists join the cycle collector's registry only once something is stored into
    // them (see `register_closure`): an object that is never changed after it is built cannot be
    // part of a cycle.
    (*p).reg_idx = if kind == KIND_STR { 0 } else { NOREG };
    live_add(1);
    p
}

unsafe fn grow(p: P, need: usize, elem: usize) {
    if need <= (*p).cap {
        return;
    }
    let cap = need.max((*p).cap * 2).max(4);
    let n = os::realloc((*p).data, cap * elem);
    if n.is_null() {
        os::write_stderr(b"out of memory habibi\n");
        os::exit(70);
    }
    (*p).data = n;
    (*p).cap = cap;
}

// ----------------------------------------------------------------- strings

unsafe fn make_str(bytes: &[u8]) -> P {
    // Header and text in one allocation; `managed = 1` marks the data as inline.
    let p = new_obj_with(KIND_STR, bytes.len() + 1);
    (*p).managed = 1;
    (*p).data = (p as *mut u8).add(core::mem::size_of::<Obj>());
    (*p).cap = bytes.len() + 1;
    core::ptr::copy_nonoverlapping(bytes.as_ptr(), (*p).data, bytes.len());
    (*p).len = bytes.len();
    p
}

unsafe fn bytes<'a>(p: P) -> &'a [u8] {
    if p.is_null() || (*p).data.is_null() {
        &[]
    } else {
        core::slice::from_raw_parts((*p).data, (*p).len)
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_str_lit(ptr: *const u8, len: usize) -> P {
    make_str(core::slice::from_raw_parts(ptr, len))
}

#[no_mangle]
pub unsafe extern "C" fn hb_str_concat(a: P, b: P) -> P {
    let (x, y) = (bytes(a), bytes(b));
    let p = new_obj_with(KIND_STR, x.len() + y.len() + 1);
    (*p).managed = 1;
    (*p).data = (p as *mut u8).add(core::mem::size_of::<Obj>());
    (*p).cap = x.len() + y.len() + 1;
    core::ptr::copy_nonoverlapping(x.as_ptr(), (*p).data, x.len());
    core::ptr::copy_nonoverlapping(y.as_ptr(), (*p).data.add(x.len()), y.len());
    (*p).len = x.len() + y.len();
    p
}

/// `s = s + b`: when `a` is referenced only by the variable being assigned and has spare room,
/// append in place; otherwise copy into a string with room to grow. Returns a new reference.
#[no_mangle]
pub unsafe extern "C" fn hb_str_append(a: P, b: P) -> P {
    if a.is_null() {
        return hb_retain(b);
    }
    let blen = (*b).len;
    let need = (*a).len + blen + 1;
    if a != b && (*a).rc.load(Relaxed) == 1 && (*a).managed == 1 && need <= (*a).cap {
        core::ptr::copy_nonoverlapping((*b).data, (*a).data.add((*a).len), blen);
        (*a).len += blen;
        *(*a).data.add((*a).len) = 0;
        return hb_retain(a);
    }
    let cap = need * 2;
    let p = new_obj_with(KIND_STR, cap);
    (*p).managed = 1;
    (*p).data = (p as *mut u8).add(core::mem::size_of::<Obj>());
    (*p).cap = cap;
    let alen = (*a).len;
    core::ptr::copy_nonoverlapping((*a).data, (*p).data, alen);
    core::ptr::copy_nonoverlapping((*b).data, (*p).data.add(alen), blen);
    (*p).len = alen + blen;
    p
}

#[no_mangle]
pub unsafe extern "C" fn hb_str_eq(a: P, b: P) -> u8 {
    if a.is_null() || b.is_null() {
        return (a == b) as u8;
    }
    (bytes(a) == bytes(b)) as u8
}

#[no_mangle]
pub unsafe extern "C" fn hb_str_cmp(a: P, b: P) -> i64 {
    match bytes(a).cmp(bytes(b)) {
        core::cmp::Ordering::Less => -1,
        core::cmp::Ordering::Equal => 0,
        core::cmp::Ordering::Greater => 1,
    }
}

/// The string's own NUL-terminated buffer. Valid while the string is alive,
/// so generated code keeps a reference until the C call returns.
#[no_mangle]
pub unsafe extern "C" fn hb_str_to_cstr(s: P) -> *const u8 {
    (*s).data
}

#[no_mangle]
pub unsafe extern "C" fn hb_str_len(s: P) -> i64 {
    if s.is_null() {
        0
    } else {
        (*s).len as i64
    }
}

fn fmt_int(mut v: i64, out: &mut Vec<u8>) {
    if v == 0 {
        out.push(b'0');
        return;
    }
    let neg = v < 0;
    let mut tmp = [0u8; 20];
    let mut i = tmp.len();
    while v != 0 {
        i -= 1;
        tmp[i] = b'0' + (v % 10).unsigned_abs() as u8;
        v /= 10;
    }
    if neg {
        out.push(b'-');
    }
    out.extend_from_slice(&tmp[i..]);
}

#[no_mangle]
pub unsafe extern "C" fn hb_str_from_int(v: i64) -> P {
    let mut out = Vec::new();
    fmt_int(v, &mut out);
    make_str(&out)
}

#[no_mangle]
pub unsafe extern "C" fn hb_str_from_bool(v: u8) -> P {
    make_str(if v != 0 { b"Halal" } else { b"Haram" })
}

struct VecWriter<'a>(&'a mut Vec<u8>);
impl core::fmt::Write for VecWriter<'_> {
    fn write_str(&mut self, t: &str) -> core::fmt::Result {
        self.0.extend_from_slice(t.as_bytes());
        Ok(())
    }
}

/// Shortest text that reads back as the same float, spelled like most languages print floats:
/// `3.0`, `2.5`, `1e+16`, `1e-05`, `nan`, `inf`.
#[no_mangle]
pub unsafe extern "C" fn hb_str_from_float(v: f64) -> P {
    use core::fmt::Write;
    let mut out = Vec::new();
    if v.is_nan() {
        out.extend_from_slice(b"nan");
    } else if v.is_infinite() {
        out.extend_from_slice(if v > 0.0 { b"inf" } else { b"-inf" });
    } else {
        let mut raw = Vec::new();
        let _ = write!(VecWriter(&mut raw), "{v:?}");
        match raw.iter().position(|&c| c == b'e') {
            None => out = raw,
            Some(i) => {
                out.extend_from_slice(&raw[..i]);
                out.push(b'e');
                let exp = &raw[i + 1..];
                let (sign, digits) = match exp.first() {
                    Some(b'-') => (b'-', &exp[1..]),
                    _ => (b'+', exp),
                };
                out.push(sign);
                if digits.len() < 2 {
                    out.push(b'0');
                }
                out.extend_from_slice(digits);
            }
        }
    }
    make_str(&out)
}

#[no_mangle]
pub unsafe extern "C" fn hb_str_to_int(s: P) -> i64 {
    let b = bytes(s);
    let (neg, digits) = match b.first() {
        Some(b'-') => (true, &b[1..]),
        _ => (false, b),
    };
    let mut v: i64 = 0;
    for &c in digits {
        if !c.is_ascii_digit() {
            return 0;
        }
        v = v.wrapping_mul(10).wrapping_add((c - b'0') as i64);
    }
    if neg {
        v.wrapping_neg()
    } else {
        v
    }
}

// ----------------------------------------------------------------- I/O

#[no_mangle]
pub unsafe extern "C" fn hb_println(s: P) {
    let mut v = Vec::with_capacity((*s).len + 1);
    v.extend_from_slice(bytes(s));
    v.push(b'\n');
    os::write_stdout(&v);
}

#[no_mangle]
pub unsafe extern "C" fn hb_read_line(prompt: P) -> P {
    let _blocking = crate::sched::BlockGuard::new();
    if !prompt.is_null() && (*prompt).len > 0 {
        os::write_stdout(bytes(prompt));
    }
    let mut line = Vec::new();
    let mut c = [0u8; 1];
    while os::read_stdin(&mut c) == 1 {
        if c[0] == b'\n' {
            break;
        }
        line.push(c[0]);
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    make_str(&line)
}

#[no_mangle]
pub unsafe extern "C" fn hb_sleep_ms(ms: i64) {
    if ms > 0 {
        os::sleep_ms(ms as u64);
    }
}

// ------------------------------------------------------- records and lists

#[no_mangle]
pub unsafe extern "C" fn hb_alloc_record(slots: usize, mask: u64) -> P {
    maybe_collect();
    // One allocation: the header, then the slots. `managed = 1` on a record means "data is inline".
    let n = slots.max(1);
    let p = new_obj_with(KIND_REC, n * 8);
    (*p).mask = mask;
    (*p).managed = 1;
    (*p).data = (p as *mut u8).add(core::mem::size_of::<Obj>());
    (*p).cap = n;
    (*p).len = slots;
    p
}

#[no_mangle]
pub unsafe extern "C" fn hb_alloc_list(managed: u32) -> P {
    maybe_collect();
    let p = new_obj(KIND_LIST);
    // 0 = plain words, 1 = managed pointers, 2 = packed bytes (bool).
    (*p).managed = (managed == 1) as u8;
    if managed == 2 {
        (*p).flags |= F_BYTES;
    }
    p
}

#[no_mangle]
pub unsafe extern "C" fn hb_len(x: P) -> i64 {
    if x.is_null() {
        return 0;
    }
    if (*x).kind == KIND_STR {
        return (*x).len as i64;
    }
    lock(&(*x).lock);
    let n = (*x).len as i64;
    unlock(&(*x).lock);
    n
}

unsafe fn owns(p: P, i: usize) -> bool {
    if (*p).kind == KIND_LIST {
        (*p).managed != 0
    } else {
        i < 64 && ((*p).mask >> i) & 1 != 0
    }
}

unsafe fn slot(p: P, i: usize) -> *mut usize {
    ((*p).data as *mut usize).add(i)
}

/// Element width in bytes: 1 for packed bool lists, 8 otherwise.
pub(crate) unsafe fn esz(p: P) -> usize {
    if (*p).flags & F_BYTES != 0 {
        1
    } else {
        8
    }
}

/// The `hb_alloc_list` argument that makes a list like `p`.
pub(crate) unsafe fn list_mode(p: P) -> u32 {
    if (*p).flags & F_BYTES != 0 {
        2
    } else {
        (*p).managed as u32
    }
}

pub(crate) unsafe fn rd(p: P, i: usize) -> usize {
    if (*p).flags & F_BYTES != 0 {
        *(*p).data.add(i) as usize
    } else {
        *slot(p, i)
    }
}

pub(crate) unsafe fn wr(p: P, i: usize, v: usize) {
    if (*p).flags & F_BYTES != 0 {
        *(*p).data.add(i) = v as u8;
    } else {
        *slot(p, i) = v;
    }
}

unsafe fn out_of_bounds(i: i64, n: usize) {
    let mut m = Vec::new();
    m.extend_from_slice(b"Index ");
    fmt_int(i, &mut m);
    m.extend_from_slice(b" is out of bounds habibi (length ");
    fmt_int(n as i64, &mut m);
    m.push(b')');
    let s = make_str(&m);
    hb_error_set(s);
    hb_release(s);
}

/// Returns the slot value; retains it when it is a managed pointer and `retain` is set.
#[no_mangle]
pub unsafe extern "C" fn hb_get(x: P, i: i64, retain: u32) -> usize {
    if x.is_null() {
        out_of_bounds(i, 0);
        return 0;
    }
    let locked = lock_obj(x);
    let n = (*x).len;
    if i >= 0 && (i as usize) < n {
        let v = rd(x, i as usize);
        if retain != 0 && v != 0 {
            rc_inc(v as P);
        }
        unlock_obj(x, locked);
        v
    } else {
        unlock_obj(x, locked);
        out_of_bounds(i, n);
        0
    }
}

/// Store a plain value. Managed values go through `hb_set_ref`.
#[no_mangle]
pub unsafe extern "C" fn hb_set(x: P, i: i64, v: usize) {
    if x.is_null() {
        out_of_bounds(i, 0);
        return;
    }
    let locked = lock_obj(x);
    let n = (*x).len;
    if i >= 0 && (i as usize) < n {
        wr(x, i as usize, v);
        unlock_obj(x, locked);
    } else {
        unlock_obj(x, locked);
        out_of_bounds(i, n);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_set_ref(x: P, i: i64, v: P) {
    if !v.is_null() {
        rc_inc(v);
    }
    publish(x, v);
    hb_note_store(x, v);
    if x.is_null() {
        hb_release(v);
        out_of_bounds(i, 0);
        return;
    }
    lock(&(*x).lock);
    let n = (*x).len;
    if i >= 0 && (i as usize) < n {
        let old = *slot(x, i as usize);
        *slot(x, i as usize) = v as usize;
        let owned = owns(x, i as usize);
        unlock(&(*x).lock);
        if owned {
            hb_release(old as P);
        }
    } else {
        unlock(&(*x).lock);
        hb_release(v);
        out_of_bounds(i, n);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_push(x: P, v: usize) {
    if x.is_null() {
        return;
    }
    let locked = lock_obj(x);
    let n = (*x).len;
    grow(x, n + 1, esz(x));
    wr(x, n, v);
    (*x).len = n + 1;
    unlock_obj(x, locked);
}

#[no_mangle]
pub unsafe extern "C" fn hb_push_ref(x: P, v: P) {
    publish(x, v);
    hb_note_store(x, v);
    hb_push(x, hb_retain(v) as usize);
}

// ------------------------------------------------------------------- Zakat

#[no_mangle]
pub unsafe extern "C" fn hb_retain(x: P) -> P {
    if !x.is_null() {
        rc_inc(x);
    }
    x
}

/// A task record is going away: wait for its thread, and say so if it failed unseen.
unsafe fn on_drop(p: P) {
    hb_join_task(p);
    if (*p).kind == KIND_REC && (*p).flags & F_TASK != 0 && (*p).flags & F_OBSERVED == 0 {
        let e = *slot(p, 1) as P;
        if !e.is_null() {
            os::write_stderr("⚠️  A task failed and nobody awaited it: ".as_bytes());
            os::write_stderr(bytes(e));
            os::write_stderr(b"\n");
        }
    }
}

unsafe fn destroy(p: P) {
    on_drop(p);
    if (*p).kind != KIND_STR && (*p).reg_idx != NOREG {
        lock(&REG_LOCK);
        *registry().get_unchecked_mut((*p).reg_idx as usize) = 0;
        DEAD += 1;
        if DEAD > 256 && DEAD * 2 > registry().len() && !COLLECTING {
            compact_registry();
        }
        unlock(&REG_LOCK);
    }
    // Inline payload: strings keep `cap` bytes after the header, records `cap` 8-byte slots.
    let mut total = core::mem::size_of::<Obj>();
    if (*p).kind != KIND_LIST && (*p).managed == 1 {
        total += if (*p).kind == KIND_STR {
            (*p).cap
        } else {
            (*p).cap * 8
        };
    } else {
        os::free((*p).data);
    }
    pool_free(p as *mut u8, total);
    live_add(-1);
}

#[no_mangle]
pub unsafe extern "C" fn hb_release(x: P) {
    if x.is_null() || !rc_dec(x) {
        return;
    }
    if (*x).kind == KIND_STR {
        destroy(x);
        return;
    }
    // A worklist threaded through the dying objects' own (now zero) refcount word: no allocation,
    // and a long chain cannot overflow the stack.
    (*x).rc.store(0, Relaxed);
    let mut head = x;
    while !head.is_null() {
        let p = head;
        head = (*p).rc.load(Relaxed) as P;
        on_drop(p);
        if (*p).kind == KIND_REC {
            // Only the slots the mask marks as owning pointers.
            let mut m = (*p).mask;
            while m != 0 {
                let i = m.trailing_zeros() as usize;
                m &= m - 1;
                let c = *slot(p, i) as P;
                if !c.is_null() && rc_dec(c) {
                    if (*c).kind == KIND_STR {
                        destroy(c);
                    } else {
                        (*c).rc.store(head as usize, Relaxed);
                        head = c;
                    }
                }
            }
        } else if (*p).kind == KIND_LIST && (*p).managed != 0 {
            for i in 0..(*p).len {
                let c = *slot(p, i) as P;
                if !c.is_null() && rc_dec(c) {
                    if (*c).kind == KIND_STR {
                        destroy(c);
                    } else {
                        (*c).rc.store(head as usize, Relaxed);
                        head = c;
                    }
                }
            }
        }
        destroy(p);
    }
}

/// Trial deletion: free records and lists that only reference each other.
/// Runs only while no task is running.
#[no_mangle]
pub unsafe extern "C" fn hb_collect_cycles() {
    if ACTIVE_TASKS.load(Acquire) != 0 {
        return;
    }
    compact_registry();
    COLLECTING = true;
    let all: Vec<usize> = registry().clone();
    // Trial counts live in a side table indexed by registry position.
    let mut gc: Vec<isize> = Vec::with_capacity(all.len());
    for &o in &all {
        let o = o as P;
        gc.push((*o).rc.load(Relaxed) as isize);
        (*o).flags &= !F_MARK;
    }
    for &o in &all {
        let o = o as P;
        for i in 0..(*o).len {
            if owns(o, i) {
                let c = *slot(o, i) as P;
                if !c.is_null() && (*c).kind != KIND_STR && (*c).reg_idx != NOREG {
                    gc[(*c).reg_idx as usize] -= 1;
                }
            }
        }
    }
    let mut stack: Vec<P> = Vec::new();
    for &o in &all {
        let o = o as P;
        if gc[(*o).reg_idx as usize] > 0 {
            (*o).flags |= F_MARK;
            stack.push(o);
        }
    }
    while let Some(o) = stack.pop() {
        for i in 0..(*o).len {
            if owns(o, i) {
                let c = *slot(o, i) as P;
                if !c.is_null()
                    && (*c).kind != KIND_STR
                    && (*c).reg_idx != NOREG
                    && (*c).flags & F_MARK == 0
                {
                    (*c).flags |= F_MARK;
                    stack.push(c);
                }
            }
        }
    }
    let dead: Vec<P> = all
        .iter()
        .map(|&o| o as P)
        .filter(|&o| (*o).flags & F_MARK == 0)
        .collect();
    if !dead.is_empty() {
        warn_cycles(dead.len());
    }
    for &o in &dead {
        for i in 0..(*o).len {
            if owns(o, i) {
                let c = *slot(o, i) as P;
                // Edges between dead objects vanish with them; the rest are real.
                if !c.is_null()
                    && ((*c).kind == KIND_STR || (*c).reg_idx == NOREG || (*c).flags & F_MARK != 0)
                {
                    hb_release(c);
                }
            }
            *slot(o, i) = 0;
        }
    }
    for &o in &dead {
        destroy(o);
    }
    COLLECTING = false;
}

static mut CYCLE_WARNED: bool = false;

/// Said once per run, on stderr, the first time the collector finds garbage that only referred to
/// itself. Such objects are freed, but later and at more cost than plain reference counting.
unsafe fn warn_cycles(n: usize) {
    if CYCLE_WARNED || os::env_is_set(b"HABIBI_NO_CYCLE_WARNING\0") {
        return;
    }
    CYCLE_WARNED = true;
    let mut m = Vec::new();
    m.extend_from_slice("⚠️  Zakat warning: ".as_bytes());
    fmt_int(n as i64, &mut m);
    m.extend_from_slice(
        b" object(s) were only kept alive by a reference cycle (records or lists that point at each other).
    They were freed by the cycle collector, which is slower and later than normal Zakat.
    Break the cycle before you drop the objects: set one link to NothingHabibi (HABIBI_NO_CYCLE_WARNING=1 hides this).
",
    );
    os::write_stderr(&m);
}

unsafe fn maybe_collect() {
    let live = LIVE.load(Relaxed);
    if live > GC_THRESHOLD.load(Relaxed) && ACTIVE_TASKS.load(Acquire) == 0 {
        hb_collect_cycles();
        GC_THRESHOLD.store((LIVE.load(Relaxed) * 2).max(2000), Relaxed);
    }
}

#[no_mangle]
pub extern "C" fn hb_live_objects() -> i64 {
    LIVE.load(Relaxed)
}

/// Prints `zakat: N live objects` to stderr when HABIBI_ZAKAT is set.
#[no_mangle]
pub unsafe extern "C" fn hb_report() {
    if os::env_is_set(b"HABIBI_ZAKAT\0") {
        hb_collect_cycles();
        let mut m = Vec::new();
        m.extend_from_slice(b"zakat: ");
        fmt_int(LIVE.load(Relaxed), &mut m);
        m.extend_from_slice(b" live objects\n");
        os::write_stderr(&m);
    }
}

// ------------------------------------------------------------------ errors

struct ErrSlot {
    msg: P,
    /// The scheduler's worker record for this thread (0 off the pool).
    worker: usize,
}

/// The pending error while the program is single-threaded; tasks use a slot per thread.
static mut MAIN_ERR: ErrSlot = ErrSlot {
    msg: core::ptr::null_mut(),
    worker: 0,
};

/// Hand the main thread's pending error between the static slot and its thread slot as tasks come
/// and go (`ACTIVE_TASKS` is already updated).
unsafe fn move_error(to_static: bool) {
    let main = &mut *core::ptr::addr_of_mut!(MAIN_ERR);
    let tls = os::tls_get() as *mut ErrSlot;
    if to_static {
        if !tls.is_null() {
            main.msg = (*tls).msg;
            (*tls).msg = core::ptr::null_mut();
        }
    } else {
        let m = main.msg;
        main.msg = core::ptr::null_mut();
        err_thread_slot().msg = m;
    }
}

/// A task thread is about to exist (or has been joined). Everything that skips locks while the
/// program is single-threaded keys off this count.
unsafe fn threads_begin() {
    if ACTIVE_TASKS.fetch_add(1, AcqRel) == 0 {
        move_error(false);
    }
}

unsafe fn threads_end() {
    if ACTIVE_TASKS.fetch_sub(1, AcqRel) == 1 {
        move_error(true);
    }
}

/// For tests that start their own threads: behave as if a task were running.
#[doc(hidden)]
pub unsafe fn __threads_begin() {
    threads_begin()
}
#[doc(hidden)]
pub unsafe fn __threads_end() {
    threads_end()
}

unsafe fn err_slot() -> &'static mut ErrSlot {
    if single() {
        return &mut *core::ptr::addr_of_mut!(MAIN_ERR);
    }
    err_thread_slot()
}

unsafe fn err_thread_slot() -> &'static mut ErrSlot {
    let p = os::tls_get() as *mut ErrSlot;
    if !p.is_null() {
        return &mut *p;
    }
    let n = os::calloc(1, core::mem::size_of::<ErrSlot>()) as *mut ErrSlot;
    os::tls_set(n as usize);
    &mut *n
}

pub(crate) unsafe fn sched_tls_get() -> usize {
    let p = os::tls_get() as *mut ErrSlot;
    if p.is_null() {
        0
    } else {
        (*p).worker
    }
}
pub(crate) unsafe fn sched_tls_set(w: usize) {
    err_thread_slot().worker = w;
}

pub(crate) unsafe fn hb_env_int(name: &[u8]) -> Option<i64> {
    let v = os::env_get(name)?;
    let mut n: i64 = 0;
    for &c in v {
        if !c.is_ascii_digit() {
            return None;
        }
        n = n.checked_mul(10)?.checked_add((c - b'0') as i64)?;
    }
    Some(n)
}

pub(crate) unsafe fn hb_panic_cstr(msg: &[u8]) -> ! {
    os::write_stderr(msg);
    os::write_stderr(b"\n");
    os::exit(1)
}

/// Raise: keeps the first error if one is already pending.
#[no_mangle]
pub unsafe extern "C" fn hb_error_set(msg: P) {
    let s = err_slot();
    if s.msg.is_null() {
        s.msg = hb_retain(msg);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_error_check() -> u8 {
    (!err_slot().msg.is_null()) as u8
}

/// Take the pending error (owned by the caller), leaving none pending.
#[no_mangle]
pub unsafe extern "C" fn hb_error_clear() -> P {
    let s = err_slot();
    let m = s.msg;
    s.msg = core::ptr::null_mut();
    m
}

/// `wallah` lied: not catchable, exit code 86.
#[no_mangle]
pub unsafe extern "C" fn hb_kaffarah_panic(what: P) -> ! {
    let mut m = Vec::new();
    m.extend_from_slice("💀 KAFFARAH ERROR: You swore WALLAH that '".as_bytes());
    m.extend_from_slice(bytes(what));
    m.extend_from_slice(
        b"' wasn't NothingHabibi and you LIED! Go optimize 10 nested loops as penalty.\n",
    );
    os::write_stderr(&m);
    os::exit(86)
}

/// An error nobody caught.
#[no_mangle]
pub unsafe extern "C" fn hb_uncaught() -> ! {
    let m = hb_error_clear();
    let mut v = Vec::new();
    v.extend_from_slice("💥 YaAllah! Uncaught error: ".as_bytes());
    v.extend_from_slice(bytes(m));
    v.push(b'\n');
    os::write_stderr(&v);
    os::exit(1)
}

// ------------------------------------------------------------------- tasks
//
// A task is a record: slot 0 = result, slot 1 = error message, slots 2.. = arguments.
// `fn` receives the task and runs on its own OS thread.

type TaskFn = unsafe extern "C" fn(P);

#[no_mangle]
pub unsafe extern "C" fn hb_spawn(task: P, f: TaskFn) -> P {
    // Everything the task can reach is now visible to two threads.
    mark_shared(task);
    flag_set(task, F_RUNNING | F_TASK);
    threads_begin();
    let launch = pool_alloc(16) as *mut usize;
    *launch = task as usize;
    *launch.add(1) = f as usize;
    match os::thread_spawn(task_entry, launch as usize) {
        Some(t) => {
            lock(&REG_LOCK);
            let th = &mut *core::ptr::addr_of_mut!(THREADS);
            th.push((task as usize, t));
            unlock(&REG_LOCK);
        }
        None => {
            // Could not start a thread: run it here instead.
            flag_clear(task, F_RUNNING);
            threads_end();
            pool_free(launch as *mut u8, 16);
            task_body(task, f);
        }
    }
    task
}

static mut THREADS: Vec<(usize, usize)> = Vec::new();

unsafe fn task_body(task: P, f: TaskFn) {
    f(task);
    // Whatever error the thread ended with belongs to the task.
    let e = hb_error_clear();
    if !e.is_null() {
        let old = *slot(task, 1);
        *slot(task, 1) = e as usize;
        hb_release(old as P);
    }
}

extern "C" fn task_entry(arg: usize) {
    unsafe {
        let launch = arg as *mut usize;
        let (task, f) = (
            *launch as P,
            core::mem::transmute::<usize, TaskFn>(*launch.add(1)),
        );
        pool_free(launch as *mut u8, 16);
        task_body(task, f)
    }
}

unsafe fn hb_join_task(p: P) {
    if (*p).flags & F_RUNNING != 0 {
        flag_clear(p, F_RUNNING);
        lock(&REG_LOCK);
        let th = &mut *core::ptr::addr_of_mut!(THREADS);
        let t = th
            .iter()
            .position(|e| e.0 == p as usize)
            .map(|i| th.swap_remove(i).1);
        unlock(&REG_LOCK);
        if let Some(t) = t {
            os::thread_join(t);
        }
        threads_end();
    }
}

/// Wait for a task; its error, if any, is raised in the waiting thread.
#[no_mangle]
pub unsafe extern "C" fn hb_await(task: P) {
    hb_join_task(task);
    flag_set(task, F_OBSERVED);
    let e = *slot(task, 1) as P;
    if !e.is_null() {
        hb_error_set(e);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_join_all(tasks: P) {
    for i in 0..hb_len(tasks) {
        let t = hb_get(tasks, i, 0) as P;
        hb_await(t);
    }
}

// ------------------------------------------------------------------ server

/// `HabibiComeToPort`: answer every request with the greeting. `max_requests <= 0` means forever.
/// Port 0 picks a free port; the chosen one is announced on stdout.
#[no_mangle]
pub unsafe extern "C" fn hb_serve_port(port: i64, greeting: P, max_requests: i64) {
    let Some((fd, bound)) = (if (0..=65535).contains(&port) {
        os::tcp_listen(port as u16)
    } else {
        None
    }) else {
        let m = make_str(b"Could not open that port habibi. Someone is already sitting there");
        hb_error_set(m);
        hb_release(m);
        return;
    };
    let mut line = Vec::new();
    line.extend_from_slice(b"Habibi, come to localhost:");
    fmt_int(bound as i64, &mut line);
    line.push(b'\n');
    os::write_stdout(&line);

    let mut body = Vec::new();
    body.extend_from_slice(bytes(greeting));
    body.push(b'\n');
    let mut reply = Vec::new();
    reply.extend_from_slice(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: ",
    );
    fmt_int(body.len() as i64, &mut reply);
    reply.extend_from_slice(b"\r\nConnection: close\r\n\r\n");
    reply.extend_from_slice(&body);

    let mut served = 0i64;
    while max_requests <= 0 || served < max_requests {
        let c = os::tcp_accept(fd);
        if c < 0 {
            continue;
        }
        // Read until the blank line that ends the request head (or the guest leaves).
        let mut tail = [0u8; 4];
        let mut buf = [0u8; 512];
        'head: loop {
            let n = os::fd_read(c, &mut buf);
            if n <= 0 {
                break;
            }
            for &b in &buf[..n as usize] {
                tail = [tail[1], tail[2], tail[3], b];
                if tail == *b"\r\n\r\n" || tail[2..] == *b"\n\n" {
                    break 'head;
                }
            }
        }
        os::write_all(c, &reply);
        os::fd_close(c);
        served += 1;
    }
    os::fd_close(fd);
}

// ------------------------------------------- helpers the generated code calls
//
// These are the everyday builtins (Mabrook, Dice, shout, split ...) and the
// error plumbing that `try`/`finally`/`withWasta` lower to.

fn msg(text: &[u8]) -> P {
    unsafe { make_str(text) }
}

#[no_mangle]
pub unsafe extern "C" fn hb_nothing() -> P {
    msg(b"NothingHabibi")
}

#[no_mangle]
pub unsafe extern "C" fn hb_str_or_nothing(x: P) -> P {
    if x.is_null() {
        hb_nothing()
    } else {
        hb_retain(x)
    }
}

/// Raise, replacing whatever error was pending.
#[no_mangle]
pub unsafe extern "C" fn hb_raise(m: P) {
    let s = err_slot();
    let old = s.msg;
    s.msg = hb_retain(m);
    hb_release(old);
}

fn raise_text(text: &[u8]) {
    unsafe {
        let m = msg(text);
        hb_raise(m);
        hb_release(m);
    }
}

/// Put a previously taken error back (a null `m` means none was pending).
#[no_mangle]
pub unsafe extern "C" fn hb_error_restore(m: P) {
    if !m.is_null() {
        hb_raise(m);
    }
}

/// `--habibi-relax`: report the pending error and carry on with the next line.
#[no_mangle]
pub unsafe extern "C" fn hb_relax_skip() {
    let e = hb_error_clear();
    let mut v = Vec::new();
    v.extend_from_slice("😌 No problem habibi, skipping that broken line! (".as_bytes());
    v.extend_from_slice(bytes(e));
    v.extend_from_slice(b")\n");
    os::write_stderr(&v);
    hb_release(e);
}

#[no_mangle]
pub unsafe extern "C" fn hb_wasta() {
    os::write_stderr("🕶️ WASTA ACTIVATED: Illegal operation detected... oh, you know the CEO? Say less habibi, looking the other way.\n".as_bytes());
}

#[no_mangle]
pub unsafe extern "C" fn hb_div_int(a: i64, b: i64) -> i64 {
    if b == 0 {
        raise_text(b"Division by zero habibi, even Wasta needs to be asked for");
        0
    } else {
        a.wrapping_div(b)
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_mod_int(a: i64, b: i64) -> i64 {
    if b == 0 {
        raise_text(b"Modulo by zero habibi");
        0
    } else {
        a.wrapping_rem(b)
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_div_float(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        raise_text(b"Division by zero habibi, even Wasta needs to be asked for");
        0.0
    } else {
        a / b
    }
}

fn floor(x: f64) -> f64 {
    let t = x as i64 as f64;
    if t > x {
        t - 1.0
    } else {
        t
    }
}

/// `BargainDown`: round down and announce the price.
#[no_mangle]
pub unsafe extern "C" fn hb_bargain(x: f64) -> i64 {
    if !(x > -9.0e18 && x < 9.0e18) {
        raise_text(b"That price is out of this world habibi");
        return 0;
    }
    let r = floor(x) as i64;
    let mut v = Vec::new();
    v.extend_from_slice(b"Best price habibi, ");
    fmt_int(r, &mut v);
    v.extend_from_slice(b".\n");
    os::write_stdout(&v);
    r
}

static RNG: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn xorshift(mut x: u64) -> u64 {
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    x
}

/// A float in [0, 1). `HABIBI_SEED` makes luck repeatable.
#[no_mangle]
pub unsafe extern "C" fn hb_naseeb() -> f64 {
    use core::sync::atomic::Ordering::Relaxed;
    if RNG.load(Relaxed) == 0 {
        let mut state = match os::env_get(b"HABIBI_SEED\0") {
            Some(seed) => {
                let mut h = 0u64;
                for &c in seed {
                    h = h.wrapping_mul(31).wrapping_add(c as u64);
                }
                h.wrapping_mul(2654435761) | 1
            }
            None => os::monotonic_ticks() | 1,
        };
        for _ in 0..8 {
            state = xorshift(state);
        }
        let _ = RNG.compare_exchange(0, state, Relaxed, Relaxed);
    }
    let mut cur = RNG.load(Relaxed);
    loop {
        let next = xorshift(cur);
        match RNG.compare_exchange_weak(cur, next, Relaxed, Relaxed) {
            Ok(_) => return (next >> 11) as f64 / 9007199254740992.0,
            Err(seen) => cur = seen,
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_dice(sides: i64) -> i64 {
    if sides < 1 {
        raise_text(b"A dice needs at least 1 side habibi");
        return 0;
    }
    (1 + (hb_naseeb() * sides as f64) as i64).min(sides)
}

#[no_mangle]
pub unsafe extern "C" fn hb_mabrook(text: P) {
    let mut v = Vec::new();
    v.extend_from_slice("🎉 MABROOK! ".as_bytes());
    v.extend_from_slice(bytes(text));
    v.push(b'\n');
    os::write_stdout(&v);
}

#[no_mangle]
pub unsafe extern "C" fn hb_bukra(what: P) {
    let mut v = Vec::new();
    v.extend_from_slice("🗓️ Bukra, inshallah: ".as_bytes());
    v.extend_from_slice(bytes(what));
    v.push(b'\n');
    os::write_stdout(&v);
}

#[no_mangle]
pub unsafe extern "C" fn hb_distrust(message: P) {
    let mut v = Vec::new();
    v.extend_from_slice(b"Trust was broken: ");
    v.extend_from_slice(bytes(message));
    raise_text(&v);
}

#[no_mangle]
pub unsafe extern "C" fn hb_to_int(x: P) -> i64 {
    let b = bytes(x);
    let (neg, digits) = match b.first() {
        Some(b'-') => (true, &b[1..]),
        _ => (false, b),
    };
    if digits.is_empty() || digits.len() > 18 || !digits.iter().all(|c| c.is_ascii_digit()) {
        let mut v = Vec::new();
        v.push(b'\'');
        v.extend_from_slice(b);
        v.extend_from_slice(b"' is not a number habibi");
        raise_text(&v);
        return 0;
    }
    let mut n = 0i64;
    for &c in digits {
        n = n * 10 + (c - b'0') as i64;
    }
    if neg {
        -n
    } else {
        n
    }
}

unsafe fn recase(x: P, upper: bool) -> P {
    let mut v = Vec::from(bytes(x));
    for c in v.iter_mut() {
        if upper {
            c.make_ascii_uppercase()
        } else {
            c.make_ascii_lowercase()
        }
    }
    make_str(&v)
}

#[no_mangle]
pub unsafe extern "C" fn hb_upper(x: P) -> P {
    recase(x, true)
}

#[no_mangle]
pub unsafe extern "C" fn hb_lower(x: P) -> P {
    recase(x, false)
}

fn find_at(s: &[u8], sub: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    while i + sub.len() <= s.len() {
        if &s[i..i + sub.len()] == sub {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[no_mangle]
pub unsafe extern "C" fn hb_has(x: P, sub: P) -> u8 {
    find_at(bytes(x), bytes(sub), 0).is_some() as u8
}

#[no_mangle]
pub unsafe extern "C" fn hb_slice(x: P, a: i64, b: i64) -> P {
    let s = bytes(x);
    let lo = a.max(0) as usize;
    let hi = (b.max(0) as usize).min(s.len());
    make_str(if lo < hi { &s[lo..hi] } else { &[] })
}

/// A new list of new strings. Splitting by nothing raises an error and gives an empty list.
#[no_mangle]
pub unsafe extern "C" fn hb_split(x: P, sep: P) -> P {
    let list = hb_alloc_list(1);
    let (s, d) = (bytes(x), bytes(sep));
    if d.is_empty() {
        raise_text(b"Cannot split by nothing habibi");
        return list;
    }
    let mut start = 0;
    while let Some(at) = find_at(s, d, start) {
        hb_push(list, make_str(&s[start..at]) as usize);
        start = at + d.len();
    }
    hb_push(list, make_str(&s[start..]) as usize);
    list
}

#[no_mangle]
pub unsafe extern "C" fn hb_join_text(list: P, sep: P) -> P {
    let mut v = Vec::new();
    if !list.is_null() {
        lock(&(*list).lock);
        for i in 0..(*list).len {
            if i > 0 {
                v.extend_from_slice(bytes(sep));
            }
            v.extend_from_slice(bytes(*slot(list, i) as P));
        }
        unlock(&(*list).lock);
    }
    make_str(&v)
}

#[no_mangle]
pub unsafe extern "C" fn hb_echo(x: P, times: i64) -> P {
    let s = bytes(x);
    let mut v = Vec::new();
    if times > 0 && !s.is_empty() {
        if times as usize > 1_000_000 / s.len() {
            raise_text(b"That echo is too long habibi");
        } else {
            for _ in 0..times {
                v.extend_from_slice(s);
            }
        }
    }
    make_str(&v)
}

// Float and bool slots travel as 64-bit patterns.

#[no_mangle]
pub unsafe extern "C" fn hb_get_float(x: P, i: i64) -> f64 {
    f64::from_bits(hb_get(x, i, 0) as u64)
}

#[no_mangle]
pub unsafe extern "C" fn hb_set_float(x: P, i: i64, v: f64) {
    hb_set(x, i, v.to_bits() as usize)
}

#[no_mangle]
pub unsafe extern "C" fn hb_push_float(x: P, v: f64) {
    hb_push(x, v.to_bits() as usize)
}

/// Wait for a task without raising its error.
#[no_mangle]
pub unsafe extern "C" fn hb_join(task: P) {
    hb_join_task(task);
    flag_set(task, F_OBSERVED);
}
