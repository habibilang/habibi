<div align="center">

# 🕌 Habibi++

**The only programming language that checks your intentions before your types.**

[![CI](https://github.com/habibilang/habibi/actions/workflows/ci.yml/badge.svg)](https://github.com/habibilang/habibi/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT-green)](LICENSE)
![no C compiler](https://img.shields.io/badge/C%20compiler-not%20required-blue)
![written in](https://img.shields.io/badge/written%20in-Rust-orange)
![status](https://img.shields.io/badge/status-experimental-yellow)

`.hb` in, native binary out. Cranelift code generator, built-in linker, `no_std` Rust runtime.
Nothing else to install but Rust.

[Language guide](docs/LANGUAGE.md) · [Performance](docs/PERFORMANCE.md) · [Architecture](docs/ARCHITECTURE.md) · [Plugins](docs/PLUGINS.md) · [Testing](docs/TESTING.md) · [Contributing](CONTRIBUTING.md)

</div>

```habibi
niyyah: "Greet the whole world, politely"

bismillah
    say("Salam, World! Yalla, let's code.")
alhamdulillah
```

```console
$ habibi run hello.habibi
✨ Mashallah! Build succeeded with 0 errors! (Protected from evil eye)
Salam, World! Yalla, let's code.
```

> **Status:** experimental. The compiler, runtime and tests are real and run on Linux x86-64. Other targets are
> written but not all executed yet; see [Targets](#targets) and the [fine print](#fine-print-no-lies-we-swear).

## Why

* **Intentions first.** A program with no `niyyah` is rejected. The compiler judges your code, too.
* **Honest nulls.** `?T` cannot be used until you check it or swear `wallah`. Lie, and you pay the Kaffarah (exit code 86).
* **Real engineering underneath.** Typed IR, Zakat reference counting with a cycle collector, stackless tasks on a work-stealing pool, token-level macros, a C FFI, incremental builds.
* **Short keywords.** `if`, `else`, `for`, `fn`, `try`, `say`. The fun spellings still work. Keywords ignore case.
* **Funny, not cryptic.** Universal English plus the Islamic and habibi memes everyone knows.

## A taste

```habibi
niyyah: "Count how long the haggling takes"

type Offer { price: int, mood: string }

fn haggle(start: int) -> Offer {
    habibi price = start
    while price > 100 {
        price -= Dice(40) + 20
    }
    habibi mood = "fair"
    if price < 60 { mood = "robbery" }
    return Offer(price: price, mood: mood)
}

async fn slowQuote(n: int) -> int {
    Relax(10)
    return n * 2
}

bismillah
    wallah o = haggle(500)
    say("Final price ", o.price, " (", o.mood, ")")

    wallah quotes = parallel([slowQuote(1), slowQuote(2)])
    say(len(quotes), " quotes")

    try {
        throw("the carpet is flying")
    } catch (e) {
        say("Caught: ", e)
    }
alhamdulillah
```

Call C libraries directly:

```habibi
niyyah: "Call C straight from Habibi++"
extern("m") cos(x: float) -> float
extern("c") puts(s: cstring) -> int32

bismillah
    try {
        say(cos(0))
        puts("straight from libc")
    } ignore
alhamdulillah
```

## Speed

Compiled with Cranelift, so it lands near C on tight loops and ahead of Node on most of the suite
(best of 3, 2-core container, see [docs/PERFORMANCE.md](docs/PERFORMANCE.md) for every benchmark and the caveats):

| Benchmark | Habibi++ | C (gcc -O2) | Node |
|---|---|---|---|
| fib | 0.04 s | 0.02 s | 0.11 s |
| nbody | 0.55 s | 0.45 s | 0.60 s |
| binary trees | 0.45 s | n/a | 0.80 s |
| matmul | 0.04 s | n/a | 0.05 s |

## Install

You need Rust, nothing else (tested on Linux x86-64).

```sh
git clone https://github.com/habibilang/habibi && cd habibi
cargo build --release
cargo build --profile rt -p habibi-rt-static     # the runtime library
target/release/habibi run examples/hello.habibi
```

`habibi` finds `libhabibi_rt.a` next to itself (`target/rt`) or via `HABIBI_RT_LIB`.
Source files use `.hb` (`.habibi` works too). A program can be split with `import "other.hb"`; every file is
compiled to its own object and cached in `.habibi-cache/<target>/`, so after an edit only the files that changed
(or whose imported *signatures* changed) are recompiled. See `examples/project/` and
[docs/LANGUAGE.md](docs/LANGUAGE.md#files-import-and-incremental-builds).

## Commands

```
habibi run   file.habibi     habibi build file.habibi [-o out]     habibi check file.habibi
habibi targets   habibi schema   habibi build file.habibi --os linux --cpu arm64
```

| Flag | Effect |
|---|---|
| `--emit-ir` | write `<name>.hir.json`, the typed IR |
| `--emit-lir` | write `<name>.lir.json`, the low-level IR given to the code generator |
| `--habibi-relax` | a runtime error in the main block (outside `try`) skips that line |
| `--friday-guard` | refuses Fri 12:30–14:00 local time (exit 3) |
| `--emergency-habibi` | bypasses the guard |
| `--strict-fiqh` | lints become errors (unused globals, unguarded C calls) |
| `--plugin cmd` | run your own plugin (any language, JSON over stdin/stdout), see [docs/PLUGINS.md](docs/PLUGINS.md) |

## Keywords

Every keyword has a short form. The original spellings keep working, and keywords ignore case
(`Bismillah`, `bismillah` and `BISMILLAH` are the same word).

| Concept | Short | Fun original |
|---|---|---|
| Intention (mandatory) | `niyyah: "..."` | `Niyyah` |
| Program | `bismillah` … `alhamdulillah` | |
| Variable / constant | `habibi x = 1` / `wallah MAX = 3` | |
| Booleans / empty | `true` `false` / `NothingHabibi` | `Halal` `Haram` / `WallahuAlam` |
| Function / return | `fn` / `return` | `HabibiFn` / `ReturnHabibi` `GiveBack` |
| Record | `type Camel { name: string }` | `HabibiType` |
| If / else-if / else | `if` / `elif` / `else` | `CheckHabibi` `IfHabibi` / `WaitHabibi` `OrMaybe` / `KhalasThen` `ElseHabibi` |
| Loops | `while` / `for i in 0..10` / `repeat 3` | `SabrWhile` / `YallaFor` / `YallaRepeat` |
| Break / continue | `break` / `continue` | `Khalas` `Iftar` / `YallaNext` `SkipHabibi` |
| Try / catch / finally | `try` / `catch (e)` / `finally` | `Inshallah` / `Astaghfirullah` / `Alhamdulillah` |
| Swallow / throw | `try {} ignore` / `throw("...")` | `NoProblemHabibi` / `YaAllah` |
| Threads | `async fn` / `await t` / `parallel([...])` | `Sabr` / `Tawakkul` / `YallaYalla` |
| Swear a value is not empty | `x wallah` · `wallah! expr` | |
| Ignore errors and rules | `wasta { ... }` | `withWasta` |
| C library import | `extern("m") cos(x: float) -> float` | `AjnabiFn` |
| Say / ask | `say(a, b)` / `Ask(prompt)` | `YallaSay` / `Sawal` |
| Types | `int` `float` `bool` `string` `?T` `[T]`; C only: `int32` `float32` `ptr` `cstring` | |

Toys: `Relax(ms)`, `Dice(6)`, `Naseeb()`, `BargainDown(f)`, `Mabrook("...")`, `Bukra "later"`,
`TrustButVerify(cond, "why")`, and text helpers `shout` `whisper` `has` `slice` `split` `join` `echo`.
`HABIBI_SEED=anything` makes `Dice` and `Naseeb` repeatable. Server: `HabibiComeToPort(port, greeting?, maxRequests?)`.

Full details: [docs/LANGUAGE.md](docs/LANGUAGE.md).

## `wallah`: swear responsibly

```habibi
habibi plan = findPlan()      // ?string
say(plan wallah)              // crashes with a KaffarahError (exit 86) if it was empty
```

## The Haram Police

| Level | Examples |
|---|---|
| ⛔ `HaramError` | division by a constant zero, calling a global from a thread, a C call under `--strict-fiqh` |
| ⚠️ `MakruhWarning` | unused variable, three nested `if`s, `// TODO`, a C call outside `try`/`wasta`, a function over 80 lines |
| 💡 `SunnahHint` | a `habibi` that is never reassigned could be `wallah` |
| ⛔ `WajibError` | no `niyyah`, or syntax errors |

## Plugins

Plugins read and rewrite the typed IR. Write them in Rust, or in anything that can read JSON:

```python
#!/usr/bin/env python3
import json, sys
req = json.load(sys.stdin)
print(json.dumps({"diagnostics": [
    {"level": "Sunnah", "message": f"{len(req['module']['funcs'])} functions, nice", "span": None}]}))
```

```
habibi check prog.habibi --plugin ./nice.py
```

Examples: `examples/plugins/` (a linter, a rewriter), `crates/habibi-plugins/examples/` (Rust, in-process and
external). A full second backend (HIR to Python) is in `crates/habibi-ir/examples/hir_to_python.rs`.
Docs: [PLUGINS.md](docs/PLUGINS.md), [HIR.md](docs/HIR.md), [PERFORMANCE.md](docs/PERFORMANCE.md) (benchmarks vs C, Node and Python, and the known slow spots).

## Pipeline

Want to write a plugin or a backend for another language or CPU? See [docs/PLUGINS.md](docs/PLUGINS.md) and the IR spec [docs/HIR.md](docs/HIR.md).

```
.habibi ─ler─▶ tree ─sem─▶ HIR ─plugins─▶ HIR ─lower─▶ LIR ─cranelift─▶ .o ─link + libhabibi_rt.a─▶ executable
```

| Crate | Job |
|---|---|
| `habibi-ler` | lexer and parser |
| `habibi-sem` | types, nil safety, lints, thread-safety rule, conversion to HIR |
| `habibi-plugins` | NiyyahValidator, WastaPass, HaramPolice, NazarShield, plus the plugin runner |
| `habibi-ir` | the Rust-native IR: typed `HirModule`, flat `LirModule`, serde JSON |
| `habibi-lower` | HIR to LIR: Zakat retain/release, error jumps, task thunks, C marshaling |
| `habibi-cranelift` | LIR to object files for five targets, with the incremental cache |
| `habibi-link` | the linker (ELF, PE32+ and Mach-O) |
| `habibi-rt` | the `no_std` runtime, built as `libhabibi_rt.a` by `habibi-rt-static` |
| `habibi-ast` | the front end's text tree format and diagnostics |
| `habibi-cli` | the `habibi` command |

More in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Targets

| Target | Object code | Linker | Runtime | CI |
|---|---|---|---|---|
| linux/amd64 | ✅ | ✅ ELF | ✅ | built, full test suite |
| linux/arm64 | ✅ | ✅ ELF | ✅ | every example run under QEMU and on a native arm64 runner |
| freebsd/amd64 | ✅ | ✅ ELF | ✅ | `hello` run in a FreeBSD VM |
| windows/amd64 | ✅ | ✅ PE32+ | 🧪 partial: no file, process or socket builtins | examples run under Wine only, never on real Windows |
| macos/arm64 | ✅ | ✅ Mach-O | ✅ | examples run on a macOS runner |

✅ built and passing in CI (GitHub Actions); 🧪 partly done. "Run" means the compiled program's output and exit code match the
Linux build. Only Linux amd64 is tested beyond the example programs; FreeBSD runs `hello` only. These targets are
young, so expect rough edges (see the fine print), and please open an issue if one breaks.

## 20 demos (`examples/demos`)

| # | Program | What it teaches |
|---|---|---|
| 1 | `01_salam_bot` | input, text helpers |
| 2 | `02_tip_calculator` | floats, functions |
| 3 | `03_fizzbuzz_halal` | if / else-if chains |
| 4 | `04_friday_deploy_risk` | scoring, the Friday question |
| 5 | `05_todo_liar` | records, lists, `Bukra` |
| 6 | `06_souq_haggling` | loops, `Dice` |
| 7 | `07_temperature_table` | conversions |
| 8 | `08_prime_sieve` | primes, `join` |
| 9 | `09_fibonacci_rabbits` | loops, big numbers |
| 10 | `10_word_counter` | `split`, `has` |
| 11 | `11_palindrome_checker` | `slice`, text reversal |
| 12 | `12_angry_email_fixer` | `split`, `join`, `whisper` |
| 13 | `13_bank_account` | errors, `TrustButVerify` |
| 14 | `14_guess_the_number` | binary search |
| 15 | `15_coffee_budget` | percentages |
| 16 | `16_parallel_downloads` | `Sabr`, `YallaYalla` |
| 17 | `17_null_roulette` | `?T` and `wallah` (ends in a Kaffarah crash on purpose) |
| 18 | `18_unit_converter` | records in lists |
| 19 | `19_fortune_teller` | `YallaRepeat`, indexing |
| 20 | `20_welcome_server` | `HabibiComeToPort` |

## Fine print (no lies, we swear)

More in [docs/LANGUAGE.md](docs/LANGUAGE.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

- See the targets table for what CI executes.
- `eval` evaluates nothing, even with Wasta.
- Zakat is reference counting plus a cycle collector (runs when the heap grows, and at exit, never while a task runs).
- Spawned functions may not touch globals (compile error). Records and lists shared between tasks have a lock per slot access, but `c.n += 1` is not atomic. Tawakkul is not a mutex.
- Tasks are stackless coroutines on a work-stealing worker pool (see [docs/CONCURRENCY.md](docs/CONCURRENCY.md)); `HABIBI_NO_CO=1` at build time gives one OS thread per task (pthreads on Unix, `CreateThread` on Windows). Macros are described in [docs/MACROS.md](docs/MACROS.md).
- Windows is the weakest target: it has been run only under Wine, and file, process and socket builtins raise "not available on this platform yet".
- C FFI covers scalars, pointers and C strings, including `...` variadics (ints and text only, not on macOS). C structs by value or by pointer are not supported yet.
- An error in a task you never `Tawakkul` is ignored.
- Infinite recursion crashes with a segfault; there is no stack guard.
- `--habibi-relax` only skips lines in the main block, outside `Inshallah`.
- The server answers every request with the same greeting.
- `HABIBI_ZAKAT=1` prints live heap objects at exit; `HABIBI_FAKE_NOW="5 1300"` tests the Friday guard.
- `HABIBI_RT_LIB` points at `libhabibi_rt.a`; the object cache lives in `.habibi-cache/` next to the source.
- The compiler's own test suite runs on Linux (x86-64 and arm64); the other targets are checked by running the examples.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and the [Code of Conduct](CODE_OF_CONDUCT.md). Report security problems as described in [SECURITY.md](SECURITY.md). New demos, jokes that are funny worldwide, and linker fixes are all welcome.

## Tests

```sh
cargo build --profile rt -p habibi-rt-static
cargo test --release --workspace --exclude habibi-rt-static
python3 tools/fuzz/progfuzz.py 300 1     # random programs vs. a Python model
```

Model-based fuzzing, valgrind runs and task stress tests are described in [docs/TESTING.md](docs/TESTING.md).

## License

MIT. See [LICENSE](LICENSE).
