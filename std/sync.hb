niyyah: "Threads that behave: mutexes, wait groups, counters and typed channels (made by macros)"

// How to use this file
//
//   import "std/sync.hb"
//
//   Mutex      newMutex()   lock(m)   unlock(m)   tryLock(m)   locked!(m, { ... })
//   WaitGroup  newWaitGroup()   wgAdd(w, n)   wgDone(w)   wgWait(w)
//   Counter    newCounter(start)   countAdd(c, n)   countGet(c)   countSet(c, n)   (atomic)
//   Once       newOnce()   onceFirst(o)     true for exactly one caller, ever
//
//   channel!(Jobs, int, 0)        makes the type `Jobs` and these functions:
//     Jobs_make(room)             a channel that holds up to `room` items (room >= 1)
//     Jobs_send(c, v)             waits while it is full; raises an error if the channel is closed
//     Jobs_trySend(c, v) -> bool  false if it is full right now
//     Jobs_recv(c) -> ?int        waits; NothingHabibi once the channel is closed and empty
//     Jobs_tryRecv(c) -> ?int     NothingHabibi if nothing is waiting
//     Jobs_close(c)   Jobs_len(c)   Jobs_isClosed(c)   Jobs_drained(c)
//   The third argument is a throwaway value of the item type (0, "", a record...) that fills
//   empty slots. select! { ... } waits on several channels at once (docs/CONCURRENCY.md).
//
// Safe by construction: everything here is built from compare-and-swap on lists, which are
// locked by the runtime, so each operation is one atomic step. Items sent through a channel
// are shared between threads from then on; see docs/CONCURRENCY.md.

// ---- helper macros (they expand into the caller, so they need no imports)

macro locked(m, body) {
    lock($m)
    try $body finally { unlock($m) }
}

// The channel is a lock-free ring (qSend/qRecv, in the runtime) over the cells of `st`:
//   0 head, 1 tail, 2 room, 3 closed, 4 receiver events, 5 sender events, 6.. one sequence
//   number per slot. A task that finds the ring full or empty parks on an event counter with
//   futexWait and is woken by the side that changes the ring.
macro channel(Name, T, zero) {
    HabibiType $Name { st: [int], buf: [$T] }

    fn $cat(Name, _make)(room: int) -> $Name {
        TrustButVerify(room > 0, "a channel needs room for at least one item")
        wallah items: [$T] = []
        wallah cells: [int] = [0, 0, room, 0, 0, 0]
        habibi i = 0
        while i < room {
            push(items, $zero)
            push(cells, 2 * i)
            i += 1
        }
        GiveBack $Name(st: cells, buf: items)
    }

    fn $cat(Name, _trySend)(c: $Name, v: $T) -> bool {
        wallah p = qSend(c.st)
        if p == -2 { YaAllah("send on a closed channel") }
        if p < 0 { GiveBack Haram }
        c.buf[p % len(c.buf)] = v
        qSendDone(c.st, p)
        GiveBack Halal
    }

    fn $cat(Name, _send)(c: $Name, v: $T) {
        while Halal {
            wallah seen = atomicLoad(c.st, 5)
            wallah p = qSend(c.st)
            if p == -2 { YaAllah("send on a closed channel") }
            if p >= 0 {
                c.buf[p % len(c.buf)] = v
                qSendDone(c.st, p)
                GiveBack
            }
            futexWait(c.st, 5, seen)
        }
    }

    fn $cat(Name, _tryRecv)(c: $Name) -> ?$T {
        wallah p = qRecv(c.st)
        if p < 0 { GiveBack NothingHabibi }
        wallah i = p % len(c.buf)
        wallah v = c.buf[i]
        c.buf[i] = $zero
        qRecvDone(c.st, p)
        GiveBack v
    }

    fn $cat(Name, _drained)(c: $Name) -> bool {
        GiveBack atomicLoad(c.st, 3) == 1 && atomicLoad(c.st, 0) == atomicLoad(c.st, 1)
    }

    fn $cat(Name, _recv)(c: $Name) -> ?$T {
        while Halal {
            wallah seen = atomicLoad(c.st, 4)
            wallah p = qRecv(c.st)
            if p >= 0 {
                wallah i = p % len(c.buf)
                wallah v = c.buf[i]
                c.buf[i] = $zero
                qRecvDone(c.st, p)
                GiveBack v
            }
            if p == -3 { GiveBack NothingHabibi }
            futexWait(c.st, 4, seen)
        }
        GiveBack NothingHabibi
    }

    fn $cat(Name, _close)(c: $Name) { qClose(c.st) }
    fn $cat(Name, _len)(c: $Name) -> int { GiveBack atomicLoad(c.st, 1) - atomicLoad(c.st, 0) }
    fn $cat(Name, _isClosed)(c: $Name) -> bool { GiveBack atomicLoad(c.st, 3) == 1 }
}

// ---- mutex

HabibiType Mutex { st: [int] }

fn newMutex() -> Mutex { GiveBack Mutex(st: [0]) }

// st[0]: 0 free, 1 locked, 2 locked and somebody may be parked (the classic futex mutex)
fn lock(m: Mutex) {
    if casInt(m.st, 0, 0, 1) { GiveBack }
    while Halal {
        wallah c = atomicLoad(m.st, 0)
        if c != 0 {
            if c == 2 || casInt(m.st, 0, 1, 2) { futexWait(m.st, 0, 2) }
        }
        if casInt(m.st, 0, 0, 2) { GiveBack }
    }
}

fn tryLock(m: Mutex) -> bool { GiveBack casInt(m.st, 0, 0, 1) }

fn unlock(m: Mutex) {
    wallah v = atomicAdd(m.st, 0, -1)
    if v == 0 { GiveBack }
    atomicStore(m.st, 0, 0)
    TrustButVerify(v >= 0, "unlock of a mutex that was not locked")
    futexWake(m.st, 0, 1)
}

// ---- wait group: wait until a number of jobs have said they are done

HabibiType WaitGroup { st: [int] }

fn newWaitGroup() -> WaitGroup { GiveBack WaitGroup(st: [0]) }

fn wgAdd(w: WaitGroup, n: int) {
    wallah v = atomicAdd(w.st, 0, n)
    TrustButVerify(v >= 0, "the wait group count went below zero")
    if v == 0 { futexWake(w.st, 0, 0) }
}

fn wgDone(w: WaitGroup) { wgAdd(w, -1) }

fn wgWait(w: WaitGroup) {
    while Halal {
        wallah v = atomicLoad(w.st, 0)
        if v <= 0 { GiveBack }
        futexWait(w.st, 0, v)
    }
}

// ---- atomic counter

HabibiType Counter { st: [int] }

fn newCounter(start: int) -> Counter { GiveBack Counter(st: [start]) }
fn countAdd(c: Counter, n: int) -> int { GiveBack atomicAdd(c.st, 0, n) }
fn countGet(c: Counter) -> int { GiveBack atomicLoad(c.st, 0) }
fn countSet(c: Counter, n: int) { atomicStore(c.st, 0, n) }

// ---- once: exactly one caller gets `true`

HabibiType Once { st: [int] }

fn newOnce() -> Once { GiveBack Once(st: [0]) }
fn onceFirst(o: Once) -> bool { GiveBack casInt(o.st, 0, 0, 1) }
