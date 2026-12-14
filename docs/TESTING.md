# Testing and fuzzing

| Layer | What it checks | How to run |
|---|---|---|
| Unit/integration | lexer, parser, checker, LIR, linker, runtime layout | `cargo test --release --workspace --exclude habibi-rt-static` |
| End-to-end (`habibi-cli/tests/e2e.rs`) | every example, error messages, GC, tasks, inlining, packed bools, append, cycle warning, many-task stress (asserts `zakat: 0 live objects`) | part of the suite |
| Runtime model fuzz (`habibi-rt/tests/fuzz.rs`) | seeded random operations on lists, packed bool lists, maps, text append (with aliases) and random cyclic record graphs, compared with `Vec`/`HashMap`/`String`; live objects must return to baseline | `cargo test --release -p habibi-rt --test fuzz` |
| Program fuzz (`tools/fuzz/progfuzz.py`) | random Habibi++ programs (loops, branches, inlined and recursive helpers, lists, bool lists, records, text aliasing) compared with a Python model of the same program, and `HABIBI_ZAKAT=1` must report zero leaks | `python3 tools/fuzz/progfuzz.py 300 1` (count, first seed) |
| Channel fuzz (`tools/fuzz/chanfuzz.py`) | random channel operation sequences against a Python deque model, plus random producer/consumer threads whose totals must match; zero leaks | `python3 tools/fuzz/chanfuzz.py 20 1 8` |
| Coroutine tests (`crates/habibi-cli/tests/coroutines.rs`) | the same programs on 1, 2 and 4 workers and with `HABIBI_NO_CO=1` (thread per task) must print the same output and leak nothing | `cargo test -p habibi-cli --test coroutines` |

Failed fuzz programs are kept as `/tmp/fuzz_fail_<seed>.hb`.

Status when written: 340 random programs agree with the model; the runtime fuzz tests are clean
under valgrind memcheck; a compiled random program is clean under memcheck; a task program that
pushes to one shared list from three tasks gave the exact count in 200 runs.

Known limits: helgrind reports "possible races" for the runtime's hand-rolled atomics and thread
launch (it cannot see those happens-before edges), so it is not a useful signal here and no
ThreadSanitizer run has been done. Windows, macOS and FreeBSD targets are not exercised.
