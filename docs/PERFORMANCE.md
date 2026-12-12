# Performance

Measured on a 2-core Linux x86-64 container, best of 3, wall clock. Reproduce with
`cd bench && python3 run.py [names...]` (needs `gcc`, `node`, `python3`; builds each `*.hb`
with the release compiler). Sources for every benchmark are in `bench/`.

## Against C, Node and Python

| benchmark | what | Habibi++ | C -O2 | Node | Python* |
|---|---|---|---|---|---|
| fib | fib(35), recursion | **0.04s** | 0.02s | 0.13s | 1.11s |
| loop | 300M iterations int arithmetic | **0.34s** | 0.31s | 0.55s | 22.48s |
| floats | 50M float iterations + sqrt | **0.66s** | 0.76s | 0.82s | 4.75s |
| strings | 20k concats + 300k int→text | **0.03s** | 0.02s | 0.04s | 0.07s |
| lists | 10M push + 2 passes | **0.12s** | 0.08s | 0.46s | 2.23s |
| maps | 1M int + 200k text keys | **0.21s** | — | 0.29s | 0.49s |
| sort | sort 2M ints | **0.15s** | 0.36s | 0.28s | 1.09s |
| trees | binary trees depth 18 ×20 (allocation) | **0.46s** | — | 0.73s | — |
| nbody | 20M two-body steps (record fields) | **0.55s** | 0.42s | 0.56s | — |
| sieve | sieve to 20M (list of bool) | **0.19s** | 0.10s | 0.91s | — |
| mandel | mandelbrot 800×600 | **0.09s** | 0.08s | 0.11s | — |
| words | split/join/count 300k words | **0.08s** | — | 0.11s | — |
| matmul | 200x200 matrix product, `[[float]]` | **0.04s** | — | 0.05s | — |
| particles | 5M record updates in a list | **0.03s** | — | 0.04s | — |
| calls | 100M calls of two tiny helpers | **0.14s** | — | 0.25s | — |
| textmap | 300k text-key map updates | **0.05s** | — | 0.04s | — |

\* Python ran a 10x smaller workload for the loop/float/list/map/sort rows and is scaled up, so
treat its column as an estimate. Output of every implementation was compared by eye, not by script.

## What the first measurements showed, and what changed

The first run was slow in ways that were not about Cranelift:

| benchmark | before | after | speed-up |
|---|---|---|---|
| fib | 0.29s | **0.08s** | 3.6x |
| loop | 2.52s | **0.34s** | 7.4x |
| floats | 0.94s | **0.66s** | 1.4x |
| strings | 0.09s | **0.06s** | 1.5x |
| lists | 0.59s | **0.12s** | 4.9x |
| maps | 0.41s | **0.21s** | 2.0x |
| sort | 0.22s | **0.15s** | 1.5x |
| trees | 3.09s | **0.46s** | 6.7x |
| nbody | 5.92s | **0.57s** | 10.4x |
| sieve | 1.22s | **0.32s** | 3.8x |
| mandel | 0.20s | **0.15s** | 1.3x |
| words | 0.22s | **0.09s** | 2.4x |

1. **Every `%` and `/` was a runtime call plus an error-flag check.** Now a constant non-zero
   divisor is one instruction and any other divisor takes an inline fast path (zero and -1 go to
   the runtime, which keeps the error and the wrap-around semantics).
2. **Every call was followed by a runtime call to test the error flag.** A whole-module analysis
   (`habibi-lower/src/opt.rs`) now finds procedures that can never raise and drops the check after
   calls to them. This is what made `fib` 3x faster.
3. **Variables declared in the main block lived in memory.** Scalars used only by `main` are
   promoted to registers.
4. **Record fields and list elements were runtime calls with a lock and a bounds check.** Fields
   are read and written inline (null-checked); list elements too when the whole program starts no
   tasks (`Options::threads`). A bad index or a null object falls into the old slow path, so the
   error messages are unchanged.
5. **Locks and atomic reference counts were always on.** When no task is running
   (`ACTIVE_TASKS == 0`), the runtime skips locks and uses plain loads and stores; in a program
   that never starts a task the code generator also inlines `Retain` / `Release`.
6. **Allocation**: records and strings are one `calloc` (header and payload together) instead of
   two, and freeing an object graph no longer allocates a worklist.
7. **The object cache did not notice compiler changes** (stale objects were reused). The key now
   includes the compiler binary's identity.

## Known remaining problems

* **`int` and `float` lists use 8 bytes per element** (as in C). `[bool]` lists are packed to one byte
  per element, which took `sieve` from 0.62s to 0.32s; the rest of the gap to C (~3x) is bounds
  checks and reloading the list pointer on every access.
* **Allocation-heavy code** (`trees`) is now ahead of Node (0.46s vs 0.68s). The big win was
  shrinking the object header from 120 to 48 bytes (cycle-collector scratch moved to a side table,
  task fields to a thread table) plus a size-class pool allocator and inline record payloads:
  the cost was cache misses, not retain/release.
* **Record field access** reads and writes fields at a constant offset from the object (no data
  pointer load) and skips the null check when the object is statically a non-optional record
  (`--habibi-relax` keeps the check). `sqrt` is the hardware instruction and float division is
  inline with a zero check. `nbody` is 1.3x C; what is left is loop-carried values going through
  memory instead of registers.
* **Retain/release traffic**: reading a managed field or passing a managed value around still
  retains and releases it; borrowing without counting needs ownership analysis.
* **Programs that start tasks** keep atomic reference counts, but lists no task shares are accessed
  inline and without a lock: `hb_spawn` marks everything a task can reach as *shared* (and anything
  later stored into a shared object), and only shared lists take the spin lock. Four tasks that each
  build and sum a 5M-element list went from 0.60s to 0.18s, faster than doing it on one thread.
* **Repeated `s = s + x`** appends in place when the variable is the only holder of the text
  (`hb_str_append`, geometric growth), so building a 400 KB string went from 2.0s to 8ms; if the
  text is aliased the copy keeps the other holder's value intact.
* **Small functions are inlined** (LIR pass `inline_small`): a procedure of at most ~48
  instructions that calls no other procedure of the program is copied into its callers, two
  rounds deep, with its locals re-zeroed on every entry. 100M calls of two helpers went from 0.27s
  to 0.14s. A self-recursive procedure is also unrolled into itself (`fib` calls halve, 0.08s to 0.04s).
* **`push`** onto a list with spare room is two stores, no call (with tasks running, only while no
  other task can see the list). **`a[i][k]`** and `p.next.value` read through the intermediate
  list/record without taking a reference when the rest of the expression cannot free it
  (`matmul` 0.07s to 0.04s).
* **Allocation**: records and lists now join the cycle collector's registry only once something is
  stored into them after they were built (a cycle needs such a store, and `hb_note_store` registers
  the object and everything reachable from it). Trees and other build-once data never touch the
  registry. An alloc+free pair is ~200 instructions (was ~250); the rest is flat bookkeeping
  (lock checks, refcount, zeroing 64 bytes, pool free list).
* The inline paths assume the object layout in `habibi_ir::lir::obj`; a test in `habibi-rt` pins it.
