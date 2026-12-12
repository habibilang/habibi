# Habibi++ language guide

Every program has the same skeleton:

```
Niyyah: "what this program is for"      // mandatory, no intention = WajibError

HabibiFn greet(name: string) -> string {
    GiveBack "Salam " + name
}

Bismillah
    Say(greet("Tariq"))
Alhamdulillah
```

Functions go between `Niyyah` and `Bismillah`. Statements go inside `Bismillah ... Alhamdulillah`.

## Values and types

| Type | Notes |
|---|---|
| `int` | 64-bit. `/` and `%` by a constant zero is a HaramError; at run time it raises a catchable error |
| `float` | `BargainDown(f)` rounds down and prints a price; NaN or huge values raise an error |
| `bool` | `Halal` / `Haram` |
| `string` | immutable; `+` joins, and works with ints/floats (`"x" + 3`) |
| `?T` | maybe-`T`; `NothingHabibi` / `WallahuAlam` is the empty value |
| `[T]` | growable list: `push`, `len`, `xs[i]`, `xs[i] = v` |
| record | `HabibiType Camel { name: string, age: int }` built with `Camel(name: "Z", age: 7)` |

Indexing out of range raises `Index N is out of bounds habibi`.

## Variables

`habibi x = 1` is mutable. `wallah MAX = 3` is a constant. A `habibi` that is never
reassigned gets a `SunnahHint`.

## Control flow

```
CheckHabibi a > b { } WaitHabibi a == b { } KhalasThen { }     // or IfHabibi / OrMaybe / ElseHabibi
SabrWhile cond { }          YallaFor i in 0..10 { }          YallaFor x in xs { }
YallaRepeat 3 { }           Khalas / Iftar (break)           YallaNext / SkipHabibi (continue)
```

## Errors

```
Inshallah { risky() } Astaghfirullah (e) { Say("got ", e) } Alhamdulillah { cleanup() }
Inshallah { risky() } NoProblemHabibi       // swallow
YaAllah("message")                          // throw
```

Errors cross function calls, loops and `finally` blocks. An uncaught error prints
`Uncaught error` and exits with code 1. `--habibi-relax` skips the failing line instead,
but only in the main block and outside `Inshallah`. The Kaffarah error (exit 86) cannot be caught.

## `wallah` and `?T`

A `?T` cannot be used as `T` until you check `!= NothingHabibi` or swear: `x wallah`,
`x wallah .field`, `wallah! expr`. If you lied, the runtime crashes with a KaffarahError.

## Threads

```
Sabr HabibiFn fetch(n: int) -> int { ... }     // calling it starts a thread, giving a task
habibi t = fetch(1)
Say(Tawakkul t)                                 // wait for the result
habibi all = YallaYalla([fetch(1), fetch(2)])   // run several and gather the results
```

Rules, enforced by the compiler where possible:

1. **A spawned function (`Sabr`, or called inside `YallaYalla`) must not touch a global**, directly or
   through anything it calls. A global is a non-`wallah` variable declared in `Bismillah`.
   Pass what it needs as arguments and return what it computes. Violations are a HaramError.
2. Records and lists passed to several threads are safe to read and write slot by slot
   (each object has a spin lock) but a read-modify-write (`c.n += 1`) is two steps and can lose updates.
   Give each thread its own object and combine the results afterwards.
3. An error inside a task is raised again when you `Tawakkul` it. A task you never wait for
   is waited for when it is freed, and its error is dropped.
4. Tasks are real OS threads (pthreads on Linux, FreeBSD and macOS). Windows uses `CreateThread`; it has only been run under Wine, not on real Windows.

## Memory: Zakat

Records, lists and strings are reference counted ("Zakat"). Cycles (two friends who list each other)
are found by a trial-deletion collector that runs automatically when the heap doubles past a
threshold and once at exit. It only runs while no task is running. `HABIBI_ZAKAT=1` prints
`zakat: N live objects` at exit; for a correct program N is 0.

Very long chains are freed without recursion, so they cannot overflow the stack. Infinite
recursion in your own functions still crashes with a segfault (there is no stack guard yet).

**Cycle warning.** When the collector finds garbage that only referred to itself it still frees it,
but prints one warning to stderr (once per run): the objects lived longer and cost more than
plain counting. Break the cycle by setting one link to `NothingHabibi` before dropping the objects.
`HABIBI_NO_CYCLE_WARNING=1` hides the warning.

## Built-ins

`Say(a, b, ...)` `Ask(prompt)` `Relax(ms)` `Mabrook("...")` `Bukra "later"` `TrustButVerify(cond, "why")`
`Dice(n)` `Naseeb()` `BargainDown(f)` `len` `push` `str` `toInt` `shout` `whisper` `has` `slice` `split` `join`
`echo(text, n)` `HabibiComeToPort(port, greeting?, maxRequests?)`.

## `withWasta`

`withWasta { dangerous() }` suppresses errors and lets `eval`, `/` and `%` by zero through. The
rewritten operations return 0 (`eval` does nothing). It prints a WASTA ACTIVATED message each time.

## Files, `import` and incremental builds

Source files end in `.hb` (or `.habibi`; the compiler does not care). A file can import others:

```
// main.hb
niyyah: "the program"
import "souq_math.hb"          // path relative to this file

bismillah
    say(total(cart))
alhamdulillah
```

The imported file is a library: `niyyah`, `type`, `fn`, `async fn` and `extern` declarations, and **no**
`bismillah` block (so no globals either). Everything it declares can be used by name in the importing file
and, transitively, in files that import that one. Names share one namespace: declaring a function or type
that an import already has is a "that name is already taken" error. Import cycles are an error, and so are
two files with the same name in different folders.

Each file is compiled to its own object file, cached in `.habibi-cache/<target>/`. A module's cache key
contains its own code plus only the *interfaces* (names, parameter and return types, record fields) of what it
imports, so:

* editing a function body in a library recompiles that library only; its importers are reused,
* changing a signature or a type recompiles the library and every file that imports it,
* nothing changes: nothing is recompiled (only linking runs).

The build prints `⚡ 1 of 2 modules reused from the cache, 1 rebuilt`. Delete `.habibi-cache` to start over.

## C variadics

`extern("c") printf(fmt: cstring, ...) -> int32` declares a C function that takes more arguments after the
fixed ones. Extra arguments may be `int`, `int32`, `bool`, `ptr`, `cstring` or text; floats are refused
(the x86-64 convention needs a count of vector registers that the code generator cannot give). Not available
on macosx/arm64, where Apple passes variadic arguments differently.

## Compiler flags

See `habibi --help`. `--emit-ir` / `--emit-lir` write the IR as JSON ([HIR.md](HIR.md)), `--plugin` adds your own checks ([PLUGINS.md](PLUGINS.md)), `--strict-fiqh` makes unused globals errors,
`--friday-guard` refuses to build Fri 12:30-14:00 unless `--emergency-habibi`.


## Standard library builtins

These are plain calls into the runtime, defined by one table (`crates/habibi-ir/src/builtins.rs`). Overloads (`abs`, `min`, `max` on int/float) resolve by argument type. Rows marked *raises* set a catchable error on failure (missing file, refused connection...).

| call | returns | raises |
|---|---|---|
| `args()` | [text] |  |
| `exit(int)` | — |  |
| `env(text)` | text |  |
| `hasEnv(text)` | bool |  |
| `print(text)` | — |  |
| `eprint(text)` | — |  |
| `eprintln(text)` | — |  |
| `readAll()` | text |  |
| `exec(text)` | int | yes |
| `capture(text)` | text | yes |
| `nowMs()` | int |  |
| `monotonicMs()` | int |  |
| `readFile(text)` | text | yes |
| `writeFile(text, text)` | — | yes |
| `appendFile(text, text)` | — | yes |
| `fileExists(text)` | bool |  |
| `fileSize(text)` | int | yes |
| `deleteFile(text)` | — | yes |
| `makeDir(text)` | — | yes |
| `listDir(text)` | [text] | yes |
| `tcpConnect(text, int)` | int | yes |
| `tcpListen(int)` | int | yes |
| `tcpAccept(int)` | int | yes |
| `fdRead(int, int)` | text | yes |
| `fdWrite(int, text)` | int | yes |
| `fdClose(int)` | — |  |
| `sqrt(float)` | float |  |
| `sin(float)` | float |  |
| `cos(float)` | float |  |
| `tan(float)` | float |  |
| `log(float)` | float |  |
| `exp(float)` | float |  |
| `floor(float)` | float |  |
| `ceil(float)` | float |  |
| `round(float)` | float |  |
| `pow(float, float)` | float |  |
| `truncate(float)` | int |  |
| `abs(int)` | int |  |
| `abs(float)` | float |  |
| `min(int, int)` | int |  |
| `min(float, float)` | float |  |
| `max(int, int)` | int |  |
| `max(float, float)` | float |  |
| `toFloat(text)` | float | yes |
| `toFloat(int)` | float |  |
| `toInt(float)` | int (truncates toward zero) |  |
| `fixed(float, int)` | text |  |
| `trim(text)` | text |  |
| `trimStart(text)` | text |  |
| `trimEnd(text)` | text |  |
| `replace(text, text, text)` | text |  |
| `startsWith(text, text)` | bool |  |
| `endsWith(text, text)` | bool |  |
| `indexOf(text, text)` | int |  |
| `byteAt(text, int)` | int | yes |
| `charAt(text, int)` | text | yes |
| `runeLen(text)` | int |  |
| `padLeft(text, int, text)` | text |  |
| `padRight(text, int, text)` | text |  |
| `chr(int)` | text |  |
| `ord(text)` | int | yes |
| `nullPtr()` | ptr |  |
| `isNull(ptr)` | bool |  |
| `ptrOffset(ptr, int)` | ptr |  |
| `allocBytes(int)` | ptr | yes |
| `freeBytes(ptr)` | — |  |
| `peekByte(ptr, int)` | int |  |
| `peekInt32(ptr, int)` | int |  |
| `peekInt(ptr, int)` | int |  |
| `peekFloat(ptr, int)` | float |  |
| `pokeByte(ptr, int, int)` | — |  |
| `pokeInt32(ptr, int, int)` | — |  |
| `pokeInt(ptr, int, int)` | — |  |
| `pokeFloat(ptr, int, float)` | — |  |
| `cstrToStr(ptr)` | text | yes |
| `bufFromStr(text)` | ptr |  |
| `strFromBuf(ptr, int)` | text | yes |
| `atomicAdd(intList, int, int)` | int | yes |

`main` receives `argc/argv`; `args()` returns everything after the program name. `exit(n)` ends the process with that code. Windows file, process and socket builtins raise "not available on this platform yet" (not implemented in the Windows runtime layer); Unix targets are fully implemented.

### Bitwise operators
`& | ^ ~ << >>` on ints, with Rust precedence (`*` > `+` > shifts > `&` > `^` > `|` > comparisons > `&&` > `||`). `>>` is an arithmetic shift.

### List methods
`pop(l)`, `removeAt(l, i)` (both return the element), `insert(l, i, x)`, `clear(l)`, `reverse(l)`, `extend(l, other)`, plus `contains(l, x)`, `indexOf(l, x)` and `sort(l)` for lists of int, float, bool or text. Out-of-range indexes and popping an empty list raise catchable errors.

### Maps
`{K: V}` with int or text keys and any value type. `wallah ages = {"zaid": 30}`, `habibi m: {string: int} = {}`, `m[k]`, `m[k] = v`, `m[k] += 1`, `has(m, k)`, `del(m, k)`, `keys(m)`, `values(m)`, `len(m)` / `m.len`. Lookups use a hash index; entries keep insertion order; `del` is O(n) (it rebuilds the index). A missing key raises a catchable error. Maps cannot be printed whole or iterated directly: use `for k in keys(m)`.

### Namespaced imports and the standard library
`import "x.hb"` puts x's functions in scope by name; `import "x.hb" as ns` keeps them behind `ns.name(...)`. Only direct imports are visible (a file's own imports do not leak to its importers), and function symbols carry the module name, so two files may both define `helper`. Record types are global.

`import "std/NAME.hb"` finds the standard library in `$HABIBI_STD`, `std/` beside the binary, `../share/habibi/std`, or the source tree. Shipped, all written in Habibi++: `str` (repeatText, count, reverse, capitalize, center, lines, isDigit, isAlpha), `math` (gcd, lcm, isPrime, factorial, sum, mean, clamp, hypot, powInt, pi), `fs` (readLines, writeLines, copy, readOr, join2), `json` (quote, encodeStrings, encodeInts, encodeList, parseFlat for flat objects only), `net` (httpGet, serveOnce, readToEnd), `test` (ok, eqInt, eqStr, eqFloat). See `examples/std_tour.hb`.

### Not implemented yet
Bytes, enums/tuples/closures, channels, nested/variant JSON (no variant type), C callbacks, repr(C) struct sugar (use `allocBytes/peek*/poke*`), float variadics, thread pool, Zakat safepoints during tasks, stack-overflow guard.
