//! Coroutine scheduler: the runtime half of Habibi's stackless tasks.
//!
//! Design (after AuraLang's `aura_sched.h`, written again for this runtime):
//! * A task whose code can wait is compiled into a state machine (`habibi-lower::coro`): a *step*
//!   function `step(frame, co) -> i32` that returns 0 when finished and 1 when it parked. Parking
//!   costs a return; resuming costs a call. A task is a `Co` plus its frame, ~150 bytes.
//! * Workers (about one per CPU) each own a Chase-Lev deque; there is a global FIFO for overflow,
//!   yields and work from outside the pool. Idle workers spin briefly, then sleep on a `Parker`.
//!   A worker that runs out of work steals half of a victim's deque.
//! * Wake-ups never get lost: a task is IDLE, SCHED (queued), RUN or RUN_NOTIF (woken while it
//!   was still running, so it is queued again as soon as its step returns).
//! * Waiting is futex-style: `futexWait(cells, i, v)` parks only if `cells[i] == v` *while holding
//!   the bucket lock*, and `futexWake` takes the same lock, so a wake between "I looked" and "I
//!   parked" is seen. Mutexes, channels and wait groups in `std/sync.hb` are built on it.
//! * Timers are a min-heap that workers fire; no timer thread.
//! * A thread that is not a coroutine (a worker running a synchronous call, or `main`'s OS thread)
//!   waits with a `Parker`; a worker that blocks this way lets the pool start a substitute.
//!
//! Every operation a coroutine can wait on is a retry-style call `hb_co_*(co, ...) -> 1 | 0`:
//! 1 means "I registered a wake-up; park me", 0 means "go on". After the wake-up the generated
//! code makes the *same* call again, which sees `resumed` and returns 0.
use crate::{hb_release, hb_retain, os, P};
use core::cell::UnsafeCell;
use core::sync::atomic::{
    fence, AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering::*,
};

pub type StepFn = unsafe extern "C" fn(*mut u8, *mut Co) -> i32;
type NewFn = unsafe extern "C" fn(P) -> *mut u8;
type TaskFn = unsafe extern "C" fn(P);

const IDLE: u32 = 0;
const SCHED: u32 = 1;
const RUN: u32 = 2;
const RUN_NOTIF: u32 = 3;

const K_STEP: u32 = 0; // a state machine
const K_FN: u32 = 1; // a plain function that runs to the end on a worker
const K_SYNC: u32 = 2; // a thread that waits for wake-ups with its Parker
const K_MAIN: u32 = 3; // `main`: a state machine whose OS thread waits for the end

/// Byte offsets inside a coroutine frame, shared with the code generator (`habibi_ir::lir::coro`).
const FRAME_SIZE_OFF: usize = 4;

#[repr(C)]
pub struct Co {
    step: Option<StepFn>,
    frame: *mut u8,
    qnext: *mut Co,
    st: AtomicU32,
    /// A wake-up was delivered and not yet consumed by the retried operation.
    resumed: AtomicU32,
    kind: u32,
    yielded: u32,
    rec: P,
    func: usize,
    saved_err: P,
    parker: *const os::Parker,
    fut_addr: usize,
    fut_next: *mut Co,
    /// Group head only: last waiter of the group.
    fut_tail: *mut Co,
    /// Group head only: the next address that hashed to the same bucket.
    grp_next: *mut Co,
    finished: AtomicU32,
}

fn co_alloc() -> *mut Co {
    unsafe {
        let p = crate::pool_alloc(core::mem::size_of::<Co>()) as *mut Co;
        core::ptr::write_bytes(p as *mut u8, 0, core::mem::size_of::<Co>());
        p
    }
}
unsafe fn co_free(c: *mut Co) {
    crate::pool_free(c as *mut u8, core::mem::size_of::<Co>());
}

// ------------------------------------------------------------------ locks

struct Spin(AtomicBool);
impl Spin {
    const fn new() -> Spin {
        Spin(AtomicBool::new(false))
    }
    #[inline]
    fn lock(&self) {
        let mut n = 0u32;
        while self
            .0
            .compare_exchange_weak(false, true, Acquire, Relaxed)
            .is_err()
        {
            n += 1;
            if n > 200 {
                os::yield_now();
            } else {
                core::hint::spin_loop();
            }
        }
    }
    #[inline]
    fn unlock(&self) {
        self.0.store(false, Release);
    }
}

// ------------------------------------------------------------------ deques

const CAP: usize = 1024;
const MASK: i64 = (CAP - 1) as i64;
const MAX_WORKERS: usize = 64;
/// An idle worker looks for work at least this often (see `enqueue`).
const IDLE_RECHECK_NS: i64 = 1_000_000;

#[repr(align(128))]
struct Deque {
    top: AtomicI64,
    bottom: AtomicI64,
    buf: [AtomicUsize; CAP],
}

impl Deque {
    const fn new() -> Deque {
        const Z: AtomicUsize = AtomicUsize::new(0);
        Deque {
            top: AtomicI64::new(0),
            bottom: AtomicI64::new(0),
            buf: [Z; CAP],
        }
    }
    /// Owner only.
    fn push(&self, t: *mut Co) -> bool {
        let b = self.bottom.load(Relaxed);
        let top = self.top.load(Acquire);
        if b - top >= CAP as i64 {
            return false;
        }
        self.buf[(b & MASK) as usize].store(t as usize, Relaxed);
        fence(Release);
        self.bottom.store(b + 1, Relaxed);
        true
    }
    /// Owner only: the newest task.
    fn pop(&self) -> *mut Co {
        let b = self.bottom.load(Relaxed) - 1;
        self.bottom.store(b, Relaxed);
        fence(SeqCst);
        let t = self.top.load(Relaxed);
        if t > b {
            self.bottom.store(b + 1, Relaxed);
            return core::ptr::null_mut();
        }
        let mut x = self.buf[(b & MASK) as usize].load(Relaxed) as *mut Co;
        if t == b {
            if self
                .top
                .compare_exchange(t, t + 1, SeqCst, Relaxed)
                .is_err()
            {
                x = core::ptr::null_mut();
            }
            self.bottom.store(b + 1, Relaxed);
        }
        x
    }
    /// Any thread: the oldest task.
    fn steal(&self) -> *mut Co {
        let t = self.top.load(Acquire);
        fence(SeqCst);
        let b = self.bottom.load(Acquire);
        if t >= b {
            return core::ptr::null_mut();
        }
        let x = self.buf[(t & MASK) as usize].load(Relaxed) as *mut Co;
        if self
            .top
            .compare_exchange(t, t + 1, SeqCst, Relaxed)
            .is_err()
        {
            return core::ptr::null_mut();
        }
        x
    }
    fn len(&self) -> i64 {
        (self.bottom.load(Relaxed) - self.top.load(Relaxed)).max(0)
    }
}

struct Worker {
    deque: Deque,
    parker: os::Parker,
    tick: UnsafeCell<u32>,
    /// Tasks this worker has run (only the owner writes it).
    ran: AtomicU64,
    /// The task woken last: run next on this worker, and not stolen at once (a ping-pong stays on
    /// one thread; a thief takes it only if it has sat there for a while).
    next: AtomicUsize,
    seen_next: UnsafeCell<(usize, i64)>,
    rng: UnsafeCell<u32>,
    id: usize,
}
unsafe impl Sync for Worker {}

#[allow(clippy::declare_interior_mutable_const)]
const W0: Worker = Worker {
    deque: Deque::new(),
    parker: os::Parker::new(),
    tick: UnsafeCell::new(0),
    ran: AtomicU64::new(0),
    next: AtomicUsize::new(0),
    seen_next: UnsafeCell::new((0, 0)),
    rng: UnsafeCell::new(1),
    id: 0,
};
static mut WORKERS: [Worker; MAX_WORKERS] = [W0; MAX_WORKERS];
static NWORKERS: AtomicUsize = AtomicUsize::new(0);
static TARGET: AtomicUsize = AtomicUsize::new(1);

unsafe fn worker(i: usize) -> &'static Worker {
    &*core::ptr::addr_of!(WORKERS[i])
}

// global queue
static GQ_LOCK: Spin = Spin::new();
static mut GQ_HEAD: *mut Co = core::ptr::null_mut();
static mut GQ_TAIL: *mut Co = core::ptr::null_mut();
static GQ_LEN: AtomicUsize = AtomicUsize::new(0);

unsafe fn gq_push(t: *mut Co) {
    (*t).qnext = core::ptr::null_mut();
    GQ_LOCK.lock();
    if GQ_TAIL.is_null() {
        GQ_HEAD = t;
    } else {
        (*GQ_TAIL).qnext = t;
    }
    GQ_TAIL = t;
    GQ_LEN.fetch_add(1, Release);
    GQ_LOCK.unlock();
}
unsafe fn gq_pop() -> *mut Co {
    if GQ_LEN.load(Relaxed) == 0 {
        return core::ptr::null_mut();
    }
    GQ_LOCK.lock();
    let t = GQ_HEAD;
    if !t.is_null() {
        GQ_HEAD = (*t).qnext;
        if GQ_HEAD.is_null() {
            GQ_TAIL = core::ptr::null_mut();
        }
        GQ_LEN.fetch_sub(1, Release);
    }
    GQ_LOCK.unlock();
    t
}

// idle workers
static IDLE_LOCK: Spin = Spin::new();
static mut IDLE_LIST: [usize; MAX_WORKERS] = [0; MAX_WORKERS];
static NIDLE: AtomicUsize = AtomicUsize::new(0);
static SPINNING: AtomicUsize = AtomicUsize::new(0);
/// Workers inside a call that blocks their OS thread.
static BLOCKED: AtomicUsize = AtomicUsize::new(0);

unsafe fn wake_idle(force: bool) {
    fence(SeqCst);
    if NIDLE.load(Relaxed) == 0 || (!force && SPINNING.load(Relaxed) > 0) {
        return;
    }
    IDLE_LOCK.lock();
    let n = NIDLE.load(Relaxed);
    let w = if n > 0 {
        NIDLE.store(n - 1, Relaxed);
        IDLE_LIST[n - 1] + 1
    } else {
        0
    };
    IDLE_LOCK.unlock();
    if w != 0 {
        worker(w - 1).parker.unpark();
    }
}

// ------------------------------------------------------------------ worker identity

unsafe fn cur_worker() -> *const Worker {
    crate::sched_tls_get() as *const Worker
}

// ------------------------------------------------------------------ queueing

unsafe fn enqueue(t: *mut Co) {
    let w = cur_worker();
    if w.is_null() {
        gq_push(t);
        wake_idle(false);
        return;
    }
    // The newest wake-up goes to the `next` slot; whatever was there joins the deque.
    let old = (*w).next.swap(t as usize, AcqRel) as *mut Co;
    if !old.is_null() && !(*w).deque.push(old) {
        gq_push(old);
    }
    if !old.is_null() {
        // More than the one task this worker runs next: share it. (A lone woken task is run
        // right here when the current one parks; waking a sleeper would cost a system call, and
        // idle workers look again every millisecond in case it is not.)
        wake_idle(false);
    }
}

/// Deliver a wake-up to `t`: schedule it if it is parked, or note it if it is still running.
unsafe fn wake(t: *mut Co) {
    (*t).resumed.store(1, Release);
    if (*t).kind == K_SYNC {
        (*(*t).parker).unpark();
        return;
    }
    loop {
        match (*t).st.load(Acquire) {
            IDLE => {
                if (*t)
                    .st
                    .compare_exchange(IDLE, SCHED, AcqRel, Relaxed)
                    .is_ok()
                {
                    enqueue(t);
                    return;
                }
            }
            RUN => {
                if (*t)
                    .st
                    .compare_exchange(RUN, RUN_NOTIF, AcqRel, Relaxed)
                    .is_ok()
                {
                    return;
                }
            }
            _ => return,
        }
    }
}

// ------------------------------------------------------------------ timers

struct Timers {
    lock: Spin,
    heap: UnsafeCell<alloc::vec::Vec<(i64, usize)>>,
}
unsafe impl Sync for Timers {}
static TIMERS: Timers = Timers {
    lock: Spin::new(),
    heap: UnsafeCell::new(alloc::vec::Vec::new()),
};
static NEXT_AT: AtomicI64 = AtomicI64::new(i64::MAX);

unsafe fn timer_add(at: i64, t: *mut Co) {
    TIMERS.lock.lock();
    let h = &mut *TIMERS.heap.get();
    h.push((at, t as usize));
    let mut i = h.len() - 1;
    while i > 0 {
        let p = (i - 1) / 2;
        if h[p].0 <= h[i].0 {
            break;
        }
        h.swap(p, i);
        i = p;
    }
    let earlier = at < NEXT_AT.load(Relaxed);
    NEXT_AT.store(h[0].0, Release);
    TIMERS.lock.unlock();
    // A sleeping worker must learn about an earlier deadline.
    if earlier {
        wake_idle(true);
    }
}

/// Fire every timer that is due; true if any fired.
unsafe fn timers_fire() -> bool {
    if NEXT_AT.load(Acquire) == i64::MAX {
        return false;
    }
    let now = os::mono_ns();
    let mut fired = false;
    loop {
        if NEXT_AT.load(Acquire) > now {
            return fired;
        }
        TIMERS.lock.lock();
        let h = &mut *TIMERS.heap.get();
        if h.is_empty() || h[0].0 > now {
            NEXT_AT.store(h.first().map_or(i64::MAX, |x| x.0), Release);
            TIMERS.lock.unlock();
            return fired;
        }
        let (_, t) = h.swap_remove(0);
        let n = h.len();
        let mut i = 0;
        loop {
            let (l, r) = (2 * i + 1, 2 * i + 2);
            let mut m = i;
            if l < n && h[l].0 < h[m].0 {
                m = l;
            }
            if r < n && h[r].0 < h[m].0 {
                m = r;
            }
            if m == i {
                break;
            }
            h.swap(i, m);
            i = m;
        }
        NEXT_AT.store(h.first().map_or(i64::MAX, |x| x.0), Release);
        TIMERS.lock.unlock();
        wake(t as *mut Co);
        fired = true;
    }
}

// ------------------------------------------------------------------ finding work

unsafe fn rand(w: &Worker) -> u32 {
    let r = &mut *w.rng.get();
    let mut x = *r;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *r = x;
    x
}

unsafe fn steal_from(me: &Worker, victim: &Worker) -> *mut Co {
    let n = victim.deque.len();
    if n == 0 {
        return core::ptr::null_mut();
    }
    let first = victim.deque.steal();
    if first.is_null() {
        return first;
    }
    // Take about half of what the victim had, so the next lookups hit our own deque.
    let mut more = (n - 1) / 2;
    while more > 0 {
        let x = victim.deque.steal();
        if x.is_null() {
            break;
        }
        if !me.deque.push(x) {
            gq_push(x);
        }
        more -= 1;
    }
    first
}

unsafe fn find_task(me: &Worker) -> *mut Co {
    let tick = &mut *me.tick.get();
    *tick = tick.wrapping_add(1);
    let t = *tick;
    if t % 61 == 0 {
        let x = gq_pop();
        if !x.is_null() {
            return x;
        }
    }
    if t % 32 == 0 {
        // The oldest task of our own deque must not starve behind newer ones.
        let x = me.deque.steal();
        if !x.is_null() {
            return x;
        }
    }
    if t % 8 == 0 && NEXT_AT.load(Relaxed) != i64::MAX {
        timers_fire();
    }
    // Every 16th look skips `next`, so two tasks that keep waking each other cannot starve the rest.
    if t % 16 != 0 {
        let x = me.next.swap(0, AcqRel) as *mut Co;
        if !x.is_null() {
            return x;
        }
    }
    let x = me.deque.pop();
    if !x.is_null() {
        return x;
    }
    let x = me.next.swap(0, AcqRel) as *mut Co;
    if !x.is_null() {
        return x;
    }
    let x = gq_pop();
    if !x.is_null() {
        return x;
    }
    let n = NWORKERS.load(Acquire);
    if n > 1 {
        let start = rand(me) as usize;
        for k in 0..n {
            let v = (start + k) % n;
            if v == me.id {
                continue;
            }
            let victim = worker(v);
            let x = steal_from(me, victim);
            if !x.is_null() {
                return x;
            }
            // A task that has sat in its worker's `next` slot for 20 us is not going to be run soon.
            let nx = victim.next.load(Acquire);
            if nx != 0 {
                let seen = &mut *me.seen_next.get();
                let now = os::mono_ns();
                if seen.0 != nx {
                    *seen = (nx, now);
                } else if now - seen.1 > 20_000
                    && victim.next.compare_exchange(nx, 0, AcqRel, Relaxed).is_ok()
                {
                    return nx as *mut Co;
                }
            }
        }
    }
    core::ptr::null_mut()
}

// ------------------------------------------------------------------ running tasks

unsafe fn finish(t: *mut Co) {
    let rec = (*t).rec;
    if !rec.is_null() {
        // Whatever error the task ended with belongs to the task.
        let e = crate::hb_error_clear();
        if !e.is_null() {
            let old = *crate::slot(rec, 1);
            *crate::slot(rec, 1) = e as usize;
            hb_release(old as P);
        }
        // The last slot is the "finished" word that `await` waits on.
        let done = crate::slot(rec, (*rec).len - 1) as *const AtomicI64;
        (*done).store(1, Release);
        futex_wake_addr(done as usize, usize::MAX);
        hb_release(rec);
    }
}

unsafe fn run_task(w: &Worker, t: *mut Co) {
    w.ran.store(w.ran.load(Relaxed) + 1, Relaxed);
    (*t).st.store(RUN, Relaxed);
    match (*t).kind {
        K_FN => {
            let f: TaskFn = core::mem::transmute((*t).func);
            f((*t).rec);
            finish(t);
            co_free(t);
        }
        _ => {
            if !(*t).saved_err.is_null() {
                let e = (*t).saved_err;
                (*t).saved_err = core::ptr::null_mut();
                crate::hb_error_set(e);
                hb_release(e);
            }
            let step = (*t).step.unwrap_unchecked();
            let r = step((*t).frame, t);
            if r == 0 {
                if (*t).kind == K_MAIN {
                    (*t).finished.store(1, Release);
                    (*(*t).parker).unpark();
                    return; // the OS thread frees everything
                }
                finish(t);
                let size = *((*t).frame.add(FRAME_SIZE_OFF) as *const u32) as usize;
                crate::pool_free((*t).frame, size);
                co_free(t);
                return;
            }
            // Parked. An error raised but not yet handled travels with the task, not the thread.
            if crate::hb_error_check() != 0 {
                (*t).saved_err = crate::hb_error_clear();
            }
            if (*t)
                .st
                .compare_exchange(RUN, IDLE, AcqRel, Relaxed)
                .is_err()
            {
                // Woken while running (or a yield): queue again.
                (*t).st.store(SCHED, Relaxed);
                if (*t).yielded != 0 {
                    (*t).yielded = 0;
                    gq_push(t);
                    wake_idle(false);
                } else if !w.deque.push(t) {
                    gq_push(t);
                }
            }
        }
    }
}

extern "C" fn worker_main(arg: usize) {
    unsafe {
        let w = worker(arg);
        crate::sched_tls_set(w as *const Worker as usize);
        loop {
            let t = find_task(w);
            if !t.is_null() {
                run_task(w, t);
                continue;
            }
            // Spin a little before sleeping: most wake-ups come within microseconds.
            SPINNING.fetch_add(1, SeqCst);
            let mut found = core::ptr::null_mut();
            for i in 0..200u32 {
                found = find_task(w);
                if !found.is_null() {
                    break;
                }
                if i % 16 == 15 {
                    os::yield_now();
                } else {
                    core::hint::spin_loop();
                }
            }
            if found.is_null() {
                // Register as idle, then look once more: a producer that missed us is seen here.
                IDLE_LOCK.lock();
                let n = NIDLE.load(Relaxed);
                IDLE_LIST[n] = w.id;
                NIDLE.store(n + 1, Relaxed);
                IDLE_LOCK.unlock();
                SPINNING.fetch_sub(1, SeqCst);
                fence(SeqCst);
                found = find_task(w);
                if found.is_null() {
                    let na = NEXT_AT.load(Acquire);
                    if na == i64::MAX {
                        deadlock_check();
                    }
                    let timeout = if na == i64::MAX {
                        IDLE_RECHECK_NS
                    } else {
                        (na - os::mono_ns()).max(0).min(IDLE_RECHECK_NS)
                    };
                    if timeout != 0 {
                        w.parker.park(timeout);
                    }
                    timers_fire();
                }
                // Leave the idle list if a producer did not already remove us.
                IDLE_LOCK.lock();
                let n = NIDLE.load(Relaxed);
                for i in 0..n {
                    if IDLE_LIST[i] == w.id {
                        IDLE_LIST[i] = IDLE_LIST[n - 1];
                        NIDLE.store(n - 1, Relaxed);
                        break;
                    }
                }
                IDLE_LOCK.unlock();
            } else {
                SPINNING.fetch_sub(1, SeqCst);
            }
            if !found.is_null() {
                run_task(w, found);
            }
        }
    }
}

// ------------------------------------------------------------------ the pool

static POOL_STATE: AtomicU32 = AtomicU32::new(0); // 0 none, 1 starting, 2 up
static MULTI: AtomicBool = AtomicBool::new(false);

unsafe fn start_worker() -> bool {
    let n = NWORKERS.load(Acquire);
    if n >= MAX_WORKERS {
        return false;
    }
    let w = worker(n);
    w.parker.init();
    *w.rng.get() = (n as u32).wrapping_mul(0x9E37_79B9) | 1;
    let wp = w as *const Worker as *mut Worker;
    (*wp).id = n;
    NWORKERS.store(n + 1, Release);
    if os::thread_spawn(worker_main, n).is_none() {
        NWORKERS.store(n, Release);
        return false;
    }
    true
}

/// Start the pool: one worker for now (enough for `main`); `ensure_multi` adds the rest.
unsafe fn ensure_pool() {
    loop {
        match POOL_STATE.load(Acquire) {
            2 => return,
            0 => {
                if POOL_STATE.compare_exchange(0, 1, AcqRel, Relaxed).is_ok() {
                    let n = match crate::hb_env_int(b"HABIBI_WORKERS\0") {
                        Some(n) if n > 0 => n as usize,
                        _ => (os::cpu_count().max(1) as usize).min(MAX_WORKERS),
                    };
                    TARGET.store(n, Relaxed);
                    start_worker();
                    POOL_STATE.store(2, Release);
                }
            }
            _ => core::hint::spin_loop(),
        }
    }
}

/// The first spawn: from here on several threads run Habibi code, so locks and atomic reference
/// counts are in force (this never switches back).
unsafe fn ensure_multi() {
    ensure_pool();
    if !MULTI.swap(true, AcqRel) {
        crate::threads_begin();
        let want = TARGET.load(Relaxed);
        while NWORKERS.load(Acquire) < want {
            if !start_worker() {
                break;
            }
        }
    }
}

/// A thread is about to block (a synchronous wait): keep as many runnable workers as CPUs.
unsafe fn blocking_enter() {
    if cur_worker().is_null() {
        return;
    }
    let b = BLOCKED.fetch_add(1, AcqRel) + 1;
    let n = NWORKERS.load(Acquire);
    if n - b.min(n) < TARGET.load(Relaxed) {
        start_worker();
    }
}
/// Held around a builtin that may block its thread (files, processes, standard input): the pool
/// keeps enough other workers running meanwhile, and the deadlock detector knows it is not stuck.
pub(crate) struct BlockGuard;
impl BlockGuard {
    pub(crate) fn new() -> BlockGuard {
        unsafe { blocking_enter() };
        BlockGuard
    }
}
impl Drop for BlockGuard {
    fn drop(&mut self) {
        unsafe { blocking_exit() };
    }
}

static DL_PROGRESS: AtomicU64 = AtomicU64::new(0);
static DL_SINCE: AtomicI64 = AtomicI64::new(0);
const DEADLOCK_AFTER_NS: i64 = 400_000_000;

/// Called by a worker that is about to sleep with no timer pending. If every worker is idle, no
/// thread is inside a blocking call, nothing is queued and nothing has run for a while, then no
/// task can ever be woken: say so and stop instead of hanging forever.
unsafe fn deadlock_check() {
    let quiet = || {
        NIDLE.load(SeqCst) == NWORKERS.load(Acquire)
            && BLOCKED.load(SeqCst) == 0
            && SPINNING.load(SeqCst) == 0
            && GQ_LEN.load(SeqCst) == 0
            && NEXT_AT.load(SeqCst) == i64::MAX
    };
    let mut ran = 0u64;
    for i in 0..NWORKERS.load(Acquire) {
        ran = ran.wrapping_add(worker(i).ran.load(Relaxed));
    }
    let now = os::mono_ns();
    // Progress resets the clock; a worker that is momentarily awake does not.
    if DL_PROGRESS.swap(ran, Relaxed) != ran || DL_SINCE.load(Relaxed) == 0 {
        DL_SINCE.store(now, Relaxed);
        return;
    }
    if now - DL_SINCE.load(Relaxed) > DEADLOCK_AFTER_NS && quiet() {
        os::sleep_ms(5);
        if quiet() {
            os::write_stderr(
                "💀 Deadlock: every task is waiting and nothing is left that could wake one.\n"
                    .as_bytes(),
            );
            os::exit(1);
        }
    }
}

unsafe fn blocking_exit() {
    if !cur_worker().is_null() {
        BLOCKED.fetch_sub(1, AcqRel);
    }
}

// ------------------------------------------------------------------ spawning

#[no_mangle]
pub unsafe extern "C" fn hb_spawn_co(task: P, new: NewFn, step: StepFn) -> P {
    crate::mark_shared(task);
    crate::flag_set(task, crate::F_TASK);
    ensure_multi();
    hb_retain(task);
    let t = co_alloc();
    (*t).kind = K_STEP;
    (*t).step = Some(step);
    (*t).frame = new(task);
    (*t).rec = task;
    (*t).st.store(SCHED, Relaxed);
    enqueue(t);
    task
}

/// A task whose function never waits: it runs to the end on a worker.
#[no_mangle]
pub unsafe extern "C" fn hb_spawn_fn(task: P, f: TaskFn) -> P {
    crate::mark_shared(task);
    crate::flag_set(task, crate::F_TASK);
    ensure_multi();
    hb_retain(task);
    let t = co_alloc();
    (*t).kind = K_FN;
    (*t).func = f as usize;
    (*t).rec = task;
    (*t).st.store(SCHED, Relaxed);
    enqueue(t);
    task
}

// ------------------------------------------------------------------ frames

#[no_mangle]
pub unsafe extern "C" fn hb_co_frame_alloc(size: usize) -> *mut u8 {
    let p = crate::pool_alloc(size);
    core::ptr::write_bytes(p, 0, size);
    *(p.add(FRAME_SIZE_OFF) as *mut u32) = size as u32;
    p
}

#[no_mangle]
pub unsafe extern "C" fn hb_co_frame_free(p: *mut u8) {
    let size = *(p.add(FRAME_SIZE_OFF) as *const u32) as usize;
    crate::pool_free(p, size);
}

// ------------------------------------------------------------------ synchronous callers

/// Run a coroutine to its end from ordinary code (`main`, or a call from a thread). On a worker
/// the steps run right here and waits block the thread; elsewhere the pool runs it.
#[no_mangle]
pub unsafe extern "C" fn hb_co_run_sync(step: StepFn, frame: *mut u8) {
    if !cur_worker().is_null() {
        let pk = os::Parker::new();
        pk.init();
        let mut co: Co = core::mem::zeroed();
        co.kind = K_SYNC;
        co.parker = &pk;
        loop {
            // A K_SYNC coroutine blocks inside the operation, so a step never parks.
            if step(frame, &mut co) == 0 {
                break;
            }
        }
        pk.destroy();
        return;
    }
    ensure_pool();
    // The worker that finishes `main` touches this parker after `finished` is set, possibly
    // after we have woken up, so it must outlive this frame: allocate it and never free it.
    let pk = &*(os::calloc(1, core::mem::size_of::<os::Parker>()) as *const os::Parker);
    pk.init();
    let t = co_alloc();
    (*t).kind = K_MAIN;
    (*t).step = Some(step);
    (*t).frame = frame;
    (*t).parker = pk;
    (*t).st.store(SCHED, Relaxed);
    enqueue(t);
    while (*t).finished.load(Acquire) == 0 {
        pk.park(-1);
    }
    // `t` is leaked for the same reason (a few bytes, once per run).
}

// ------------------------------------------------------------------ futex

const BUCKETS: usize = 1024;
/// Waiters are grouped by address inside a bucket: the bucket holds a list of group heads, each
/// head chains the tasks waiting on that one address in arrival order. Waking is then O(1) even
/// when hundreds of thousands of tasks wait on one cell and another cell shares their bucket.
struct Bucket {
    lock: Spin,
    /// Waiters registered or about to register: lets `futexWake` skip the lock when nobody waits.
    n: AtomicUsize,
    groups: UnsafeCell<*mut Co>,
}
unsafe impl Sync for Bucket {}
#[allow(clippy::declare_interior_mutable_const)]
const B0: Bucket = Bucket {
    lock: Spin::new(),
    n: AtomicUsize::new(0),
    groups: UnsafeCell::new(core::ptr::null_mut()),
};
static TABLE: [Bucket; BUCKETS] = [B0; BUCKETS];

fn bucket(addr: usize) -> &'static Bucket {
    let h = ((addr >> 3) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 54;
    &TABLE[h as usize % BUCKETS]
}

/// The group for `addr` and the group before it (lock held).
unsafe fn find_group(b: &Bucket, addr: usize) -> (*mut Co, *mut Co) {
    let mut prev: *mut Co = core::ptr::null_mut();
    let mut g = *b.groups.get();
    while !g.is_null() && (*g).fut_addr != addr {
        prev = g;
        g = (*g).grp_next;
    }
    (g, prev)
}

/// Register `t` as waiting on `addr` unless `*addr != expected`. True when registered.
unsafe fn futex_enqueue(t: *mut Co, addr: usize, expected: i64) -> bool {
    let b = bucket(addr);
    // Announce first, look second; a waker stores first, looks at the count second.
    b.n.fetch_add(1, SeqCst);
    b.lock.lock();
    if (*(addr as *const AtomicI64)).load(SeqCst) != expected {
        b.lock.unlock();
        b.n.fetch_sub(1, SeqCst);
        return false;
    }
    (*t).fut_addr = addr;
    (*t).fut_next = core::ptr::null_mut();
    let (g, _) = find_group(b, addr);
    if g.is_null() {
        (*t).fut_tail = t;
        (*t).grp_next = *b.groups.get();
        *b.groups.get() = t;
    } else {
        (*(*g).fut_tail).fut_next = t;
        (*g).fut_tail = t;
    }
    b.lock.unlock();
    true
}

/// Wake up to `n` waiters of `addr`; returns how many.
pub(crate) unsafe fn futex_wake_addr(addr: usize, n: usize) -> usize {
    let b = bucket(addr);
    fence(SeqCst);
    if b.n.load(SeqCst) == 0 {
        return 0;
    }
    // Detach up to `n` waiters under the lock, wake them after it.
    b.lock.lock();
    let (g, prev) = find_group(b, addr);
    let mut first: *mut Co = core::ptr::null_mut();
    let mut last: *mut Co = core::ptr::null_mut();
    let mut count = 0usize;
    if !g.is_null() {
        let (tail, next_group) = ((*g).fut_tail, (*g).grp_next);
        let mut cur = g;
        while !cur.is_null() && count < n {
            if first.is_null() {
                first = cur;
            } else {
                (*last).fut_next = cur;
            }
            last = cur;
            cur = (*cur).fut_next;
            count += 1;
        }
        // `cur` is the new head of the group, if any is left.
        if !last.is_null() {
            (*last).fut_next = core::ptr::null_mut();
        }
        if cur.is_null() {
            if prev.is_null() {
                *b.groups.get() = next_group;
            } else {
                (*prev).grp_next = next_group;
            }
        } else {
            (*cur).fut_tail = tail;
            (*cur).grp_next = next_group;
            if prev.is_null() {
                *b.groups.get() = cur;
            } else {
                (*prev).grp_next = cur;
            }
        }
    }
    b.lock.unlock();
    if count > 0 {
        b.n.fetch_sub(count, SeqCst);
    }
    let mut c = first;
    while !c.is_null() {
        let next = (*c).fut_next;
        (*c).fut_addr = 0;
        wake(c);
        c = next;
    }
    count
}

/// Take back a registration that was not woken (a thread that stopped waiting).
unsafe fn futex_cancel(t: *mut Co) {
    let addr = (*t).fut_addr;
    if addr == 0 {
        return;
    }
    let b = bucket(addr);
    b.lock.lock();
    if (*t).fut_addr == addr {
        let (g, prev) = find_group(b, addr);
        if !g.is_null() {
            let (tail, next_group) = ((*g).fut_tail, (*g).grp_next);
            if g == t {
                let rest = (*g).fut_next;
                if rest.is_null() {
                    if prev.is_null() {
                        *b.groups.get() = next_group;
                    } else {
                        (*prev).grp_next = next_group;
                    }
                } else {
                    (*rest).fut_tail = tail;
                    (*rest).grp_next = next_group;
                    if prev.is_null() {
                        *b.groups.get() = rest;
                    } else {
                        (*prev).grp_next = rest;
                    }
                }
                (*t).fut_addr = 0;
                b.n.fetch_sub(1, SeqCst);
            } else {
                let mut p = g;
                while !p.is_null() && (*p).fut_next != t {
                    p = (*p).fut_next;
                }
                if !p.is_null() {
                    (*p).fut_next = (*t).fut_next;
                    if tail == t {
                        (*g).fut_tail = p;
                    }
                    (*t).fut_addr = 0;
                    b.n.fetch_sub(1, SeqCst);
                }
            }
        }
    }
    b.lock.unlock();
}

/// Address of `list[idx]`; a bad index is the caller's bug and is clamped to the list.
unsafe fn cell_addr(list: P, idx: i64) -> usize {
    if list.is_null() || idx < 0 || idx as usize >= (*list).len {
        crate::hb_panic_cstr(b"futex on a cell that is not there");
    }
    crate::slot(list, idx as usize) as usize
}

/// Park the calling *thread* until woken (a K_SYNC waiter).
unsafe fn sync_wait(t: *mut Co, addr: usize, expected: i64) {
    if (*t).resumed.swap(0, AcqRel) == 1 {
        return;
    }
    if futex_enqueue(t, addr, expected) {
        blocking_enter();
        while (*t).resumed.load(Acquire) == 0 {
            (*(*t).parker).park(-1);
        }
        blocking_exit();
        (*t).resumed.store(0, Release);
    }
}

/// `futexWait(cells, i, v)` for coroutines: 1 = parked until a `futexWake`, 0 = go on.
#[no_mangle]
pub unsafe extern "C" fn hb_co_futex_wait(t: *mut Co, list: P, idx: i64, expected: i64) -> u8 {
    let addr = cell_addr(list, idx);
    if (*t).kind == K_SYNC {
        sync_wait(t, addr, expected);
        return 0;
    }
    if (*t).resumed.swap(0, AcqRel) == 1 {
        return 0;
    }
    futex_enqueue(t, addr, expected) as u8
}

/// `futexWake(cells, i, n)`: wake up to `n` waiters (`n <= 0`: all). Returns how many woke.
#[no_mangle]
pub unsafe extern "C" fn hb_futex_wake(list: P, idx: i64, n: i64) -> i64 {
    let addr = cell_addr(list, idx);
    futex_wake_addr(addr, if n <= 0 { usize::MAX } else { n as usize }) as i64
}

/// `futexWait` from ordinary code (interpreter, tests): blocks the thread.
#[no_mangle]
pub unsafe extern "C" fn hb_futex_wait(list: P, idx: i64, expected: i64) {
    let addr = cell_addr(list, idx);
    let pk = os::Parker::new();
    pk.init();
    let mut co: Co = core::mem::zeroed();
    co.kind = K_SYNC;
    co.parker = &pk;
    sync_wait(&mut co, addr, expected);
    futex_cancel(&mut co);
    pk.destroy();
}

/// `await` / `join`: park until the task's finished word is set.
#[no_mangle]
pub unsafe extern "C" fn hb_co_join(t: *mut Co, task: P) -> u8 {
    let done = crate::slot(task, (*task).len - 1);
    let a = done as *const AtomicI64;
    if (*a).load(Acquire) != 0 {
        (*t).resumed.store(0, Relaxed);
        return 0;
    }
    if (*t).kind == K_SYNC {
        while (*a).load(Acquire) == 0 {
            sync_wait(t, done as usize, 0);
        }
        return 0;
    }
    if (*t).resumed.swap(0, AcqRel) == 1 && (*a).load(Acquire) != 0 {
        return 0;
    }
    futex_enqueue(t, done as usize, 0) as u8
}

// ------------------------------------------------------------------ yield and sleep

#[no_mangle]
pub unsafe extern "C" fn hb_co_yield(t: *mut Co) -> u8 {
    if (*t).kind == K_SYNC {
        os::yield_now();
        return 0;
    }
    if (*t).resumed.swap(0, AcqRel) == 1 {
        return 0;
    }
    (*t).yielded = 1;
    wake(t); // we are RUN, so this only notes it; the worker queues us when the step returns
    1
}

#[no_mangle]
pub unsafe extern "C" fn hb_co_backoff(t: *mut Co, _spins: i64) -> u8 {
    hb_co_yield(t)
}

#[no_mangle]
pub unsafe extern "C" fn hb_co_sleep(t: *mut Co, ms: i64) -> u8 {
    if (*t).kind == K_SYNC {
        if ms > 0 {
            os::sleep_ms(ms as u64);
        }
        return 0;
    }
    if (*t).resumed.swap(0, AcqRel) == 1 {
        return 0;
    }
    if ms <= 0 {
        return 0;
    }
    timer_add(os::mono_ns() + ms * 1_000_000, t);
    1
}

// ------------------------------------------------------------------ bounded queue (channels)
//
// A multi-producer multi-consumer ring after Vyukov, living in the cells of an `[int]`:
// 0 head, 1 tail, 2 room, 3 closed, 4 receiver event counter, 5 sender event counter, then one
// sequence number per slot. The items themselves sit in a second list that the library indexes
// with the position these calls hand out; a slot belongs to whoever acquired it until `*_done`.
const Q_HEAD: usize = 0;
const Q_TAIL: usize = 1;
const Q_ROOM: usize = 2;
const Q_CLOSED: usize = 3;
const Q_RSEQ: usize = 4;
const Q_SSEQ: usize = 5;
const Q_CELLS: usize = 6;

unsafe fn qcells(st: P) -> &'static [AtomicI64] {
    if st.is_null() || (*st).len < Q_CELLS + 1 {
        crate::hb_panic_cstr(b"a queue needs the cells made by its library");
    }
    let c = core::slice::from_raw_parts(crate::slot(st, 0) as *const AtomicI64, (*st).len);
    if (c[Q_ROOM].load(Relaxed) as usize) + Q_CELLS > c.len() || c[Q_ROOM].load(Relaxed) < 1 {
        crate::hb_panic_cstr(b"a queue needs the cells made by its library");
    }
    c
}

/// A position to write the next item at (take `pos % room`), -1 when full, -2 when closed.
#[no_mangle]
pub unsafe extern "C" fn hb_q_send(st: P) -> i64 {
    let c = qcells(st);
    if c[Q_CLOSED].load(Acquire) != 0 {
        return -2;
    }
    let room = c[Q_ROOM].load(Relaxed);
    loop {
        let pos = c[Q_TAIL].load(Acquire);
        let seq = c[Q_CELLS + (pos % room) as usize].load(Acquire);
        let dif = seq - 2 * pos;
        if dif == 0 {
            if c[Q_TAIL]
                .compare_exchange_weak(pos, pos + 1, SeqCst, Relaxed)
                .is_ok()
            {
                return pos;
            }
        } else if dif < 0 {
            return -1;
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_q_send_done(st: P, pos: i64) {
    let c = qcells(st);
    let room = c[Q_ROOM].load(Relaxed);
    c[Q_CELLS + (pos % room) as usize].store(2 * pos + 1, Release);
    c[Q_RSEQ].fetch_add(1, SeqCst);
    futex_wake_addr(&c[Q_RSEQ] as *const AtomicI64 as usize, 1);
}

/// A position to read the next item from, -1 when empty, -3 when empty and closed.
#[no_mangle]
pub unsafe extern "C" fn hb_q_recv(st: P) -> i64 {
    let c = qcells(st);
    let room = c[Q_ROOM].load(Relaxed);
    loop {
        let pos = c[Q_HEAD].load(Acquire);
        let seq = c[Q_CELLS + (pos % room) as usize].load(Acquire);
        let dif = seq - (2 * pos + 1);
        if dif == 0 {
            if c[Q_HEAD]
                .compare_exchange_weak(pos, pos + 1, SeqCst, Relaxed)
                .is_ok()
            {
                return pos;
            }
        } else if dif < 0 {
            if c[Q_CLOSED].load(Acquire) != 0 && c[Q_HEAD].load(Acquire) == c[Q_TAIL].load(Acquire)
            {
                return -3;
            }
            return -1;
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hb_q_recv_done(st: P, pos: i64) {
    let c = qcells(st);
    let room = c[Q_ROOM].load(Relaxed);
    c[Q_CELLS + (pos % room) as usize].store(2 * (pos + room), Release);
    c[Q_SSEQ].fetch_add(1, SeqCst);
    futex_wake_addr(&c[Q_SSEQ] as *const AtomicI64 as usize, 1);
}

#[no_mangle]
pub unsafe extern "C" fn hb_q_close(st: P) {
    let c = qcells(st);
    c[Q_CLOSED].store(1, SeqCst);
    c[Q_RSEQ].fetch_add(1, SeqCst);
    c[Q_SSEQ].fetch_add(1, SeqCst);
    futex_wake_addr(&c[Q_RSEQ] as *const AtomicI64 as usize, usize::MAX);
    futex_wake_addr(&c[Q_SSEQ] as *const AtomicI64 as usize, usize::MAX);
}

/// A loop in a state machine reached its 1024th iteration: yield if anything else wants this
/// worker (a woken task, queued work, a timer that is due), otherwise carry on.
#[no_mangle]
pub unsafe extern "C" fn hb_co_tick(t: *mut Co) -> u8 {
    if (*t).kind == K_SYNC {
        return 0;
    }
    if (*t).resumed.swap(0, AcqRel) == 1 {
        return 0;
    }
    let w = cur_worker();
    if w.is_null() {
        return 0;
    }
    let due = {
        let na = NEXT_AT.load(Relaxed);
        na != i64::MAX && os::mono_ns() >= na
    };
    if (*w).deque.len() == 0 && (*w).next.load(Relaxed) == 0 && GQ_LEN.load(Relaxed) == 0 && !due {
        return 0;
    }
    hb_co_yield(t)
}
