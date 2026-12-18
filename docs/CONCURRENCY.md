# Concurrency in Habibi++

Tasks (`Sabr` functions, started by calling them, joined with `Tawakkul` or `YallaYalla`) are
**stackless coroutines** scheduled on a **work-stealing worker pool**. The design follows
AuraLang's coroutine runtime (state-machine transform, Chase-Lev deques, parking with no lost
wake-ups); the code is written again for this compiler and runtime. No external crates.

## What the compiler does

`habibi_ir::visit::blocking_funcs` finds, for the whole program, every function that can *wait*:
one that calls `ChillHabibi`/`sleepMs`, `yieldNow`, `backoff`, `futexWait`, awaits a task, or
calls such a function. `spawn` itself does not wait. If the program starts no tasks nothing
changes (no coroutines, no atomics).

`habibi-lower/src/coro.rs` then rewrites each waiting procedure `P` at the LIR level into

| piece | job |
|---|---|
| `P__new(args) -> frame` | allocate a zeroed frame, store the arguments |
| `P__step(frame, co) -> i32` | the state machine: `0` finished, `1` parked |
| `P(args)` | the original signature, running the machine to the end on the calling thread (used by `main`) |

A frame holds the parameters, the local slots, and every register that is live across a
suspension (found by a liveness pass over the LIR). A suspension point stores those registers,
stores its number in the state, and returns "parked"; resuming dispatches on the state, reloads
them and **repeats the same call**, which the runtime answers immediately because the wake-up is
already recorded. A call of another waiting function keeps the callee's frame in the caller's
frame and repeats `callee__step` until it reports 0, so recursion and mutual recursion need no
special case.

## What the runtime does (`crates/habibi-rt/src/sched.rs`)

* one worker thread per CPU (`HABIBI_WORKERS=n` overrides), each with a Chase-Lev deque of
  1024 tasks; overflow, yields and work from outside the pool go to a global FIFO;
* a worker that runs dry spins briefly, steals half of a victim's deque, then sleeps on a
  `Parker` (pthread mutex + condition variable; polling `Sleep` on Windows) and re-checks every
  millisecond;
* task states `IDLE / SCHED / RUN / RUN_NOTIF` make a wake-up that arrives while the task is
  still running re-queue it instead of getting lost;
* `futexWait(cells, i, v)` parks only if `cells[i] == v` while holding the bucket lock, and
  `futexWake(cells, i, n)` takes the same lock, so there is no gap between "I looked" and "I
  parked". Waiters are grouped by address, so waking is O(1) with hundreds of thousands of
  waiters;
* **preemption points**: every loop inside a state machine counts iterations and calls `hb_tick`
  every 1024th; the runtime yields only if a woken task, queued work or a due timer wants the
  worker, so a busy loop cannot starve the others (a task whose body loops is made a state
  machine for this even if it never waits; a plain compute function called from one is not
  interrupted);
* **hand-offs stay on one thread**: the task woken last goes to the worker's `next` slot and runs
  right after the current one parks. A thief takes it only after it has sat there 20 µs, and
  every 16th look skips it so two tasks waking each other cannot starve the deque;
* **unseen failures are reported**: a task that ended with an error and is dropped without
  `Tawakkul`/join prints `⚠️  A task failed and nobody awaited it: ...` on stderr;
* **deadlock detection**: when every worker is idle, no thread is inside a blocking call, nothing
  is queued, no timer is pending and nothing has run for 400 ms, the program prints
  `💀 Deadlock: every task is waiting...` and exits with status 1 instead of hanging;
* `readLine`, `readFile` and `exec` count as blocking calls: the pool starts a substitute worker
  while one is inside them;
* timers are a min-heap fired by the workers (no timer thread);
* a thread that is not a coroutine (a worker running a synchronous call, `main`'s OS thread)
  waits with a `Parker`, and the pool starts a substitute worker while it does.

## The library (`std/sync.hb`)

Everything is built on `futexWait`/`futexWake` plus a few atomics: `Mutex` (the classic
three-state futex mutex), `WaitGroup`, `Counter`, `Once`, and typed channels made by
`channel!(Name, T, zero)`. A channel is a lock-free bounded MPMC ring (`qSend`/`qRecv`, after
Vyukov) over the cells of an `[int]`; a task that finds it full or empty parks on an event
counter. `select! { ... }` polls with `yieldNow`.

## Numbers (this machine, 2 cores, release build)

| test | result |
|---|---|
| 200,000 channel round trips between two tasks, 1 or 2 workers | 0.31 s (thread per task: 6.8 s) |
| 1,000,000 parked tasks released one by one, 1 worker | 1.5 s, 262 MB peak |
| `yieldNow` | 80-110 ns |
| channel send + receive, no contention | about 550 ns |

Channel operations are ordinary Habibi code around two runtime calls, so they are slower than a
hand-written runtime channel would be.

## Limits, honestly

* Preemption is at loop iterations of state machines. Straight-line compute, or a loop inside a
  plain (non-waiting) function called from a task, runs to its end on its worker.
* A coroutine runs on any worker, so thread-local assumptions in `Ajnabi` C code do not hold.
* Blocking `Ajnabi` C calls are not tracked, so they block their worker without a substitute.
* **Windows builds keep one OS thread per task** (set `HABIBI_CO=1` at build time to try the pool
  there). The pool hung under Wine in CI and could not be debugged without a Windows target, so
  it is off by default until a log shows why. It also polls with `Sleep` instead of a condition
  variable.
* macOS and FreeBSD use the pool; the monotonic clock id differs per system (1, 6, 4) and worker
  threads get a 16 MB stack because the macOS default is 512 KB.
* `HABIBI_NO_CO=1` (at build time) keeps the old thread-per-task model; the tests compare both.
