# Architecture

Habibi++ is a Rust workspace with no outside toolchain. Every stage is a crate; the last three
(code generator, linker, runtime) replace what would otherwise be a C compiler and system linker.

```
source.habibi
  │  habibi-ler       lexer + parser                      → syntax tree
  │  habibi-sem       type checker, nil safety, lints     → typed tree
  │  habibi-sem::to_hir                                   → HirModule
  │  habibi-plugins   NiyyahValidator, WastaPass, HaramPolice, NazarShield, your plugins (HIR → HIR; `--emit-ir`)
  │  habibi-lower     lowering                            → LirModule
  │  habibi-cranelift Cranelift codegen, cached           → relocatable object (.habibi-cache/<target>/)
  │  habibi-link      links object + libhabibi_rt.a       → executable
  └─ habibi-rt        no_std runtime, built as libhabibi_rt.a
```

## IR layers (`habibi-ir`)

* **HIR** keeps every source construct: `?T`, `Inshallah`, `Sabr`, records, `AjnabiFn` declarations.
  Every expression carries its type and a real `Span { file_id, line, col, len }`. Calls are already
  resolved to `Callee::User | Builtin | Foreign`. `HirModule::interface()` is the names-and-signatures
  view that the incremental cache hashes for importers.
* **LIR** is flat: procedures of basic blocks, typed registers assigned once, stack slots for locals,
  explicit `Retain`/`Release`, `ErrFlag` + `BrIf` for error checks, calls to `Internal`, `Runtime` (`hb_*`)
  or `Ajnabi { lib, symbol }`, struct layouts with byte offsets, and the list of libraries to link.

Both derive serde; the full specification is [HIR.md](HIR.md) and plugins are in [PLUGINS.md](PLUGINS.md). `habibi-lower` also contains an LIR interpreter used by tests to check lowering
without a linker.

## Modules and incremental compilation

Each `.hb` file is one module: its own `HirModule`, `LirModule` and object file. For a file with imports the
driver (`Loader` in `habibi-cli/src/main.rs`) loads the imports first, checks the file against their
interfaces (`habibi_sem::check_with`) and stores those interfaces in `HirModule.imports`. A library file has
`library: true` and no `main`. In LIR, calls into other modules use `extern_procs` (`fn.<name>` and
`task.<name>` thunks, declared as imports by Cranelift) and the linker resolves them across objects. All
functions and task thunks are exported symbols, which is why names are global.

The cache key of a module is the blake3 of its HIR JSON (including `imports`, so including the importers' view of
the interfaces) and the relax flag, the target and the backend version. That makes the rebuild rule exact: a body edit
changes only that module's HIR.

## Errors without exceptions

A pending error lives in a thread-local slot in the runtime. After every call that can fail, lowered code
asks `hb_error_check` and branches to the nearest handler or cleanup block. `try/finally`,
`--habibi-relax` and `withWasta` are built from that.

## Memory (Zakat)

Reference counts are atomic. Lowering emits retain/release for every owned temporary. Records and lists are
also listed in a registry, and `hb_collect_cycles` finds unreachable cycles by trial deletion:

1. copy each count, subtract references that come from other heap objects,
2. whatever still has a positive count is held by a variable; mark everything reachable from it,
3. unmarked objects are garbage: drop their outgoing edges and free them.

It runs when the heap doubles past a threshold and at exit, and only while no task is running.

## C libraries (`AjnabiFn`)

`AjnabiFn("m") cos(x: float) -> float` declares a C function. The checker allows `int`, `int32`, `float`,
`float32`, `bool`, `ptr` and `cstring`; a Habibi string passed as `cstring` is marshaled with
`hb_str_to_cstr` and kept alive until the call returns. The library stem becomes the right file name per
OS (`libm.so.6`, `msvcrt.dll`, `libSystem.B.dylib`) and the linker emits the import.

## Runtime (`habibi-rt`)

`#![no_std]` Rust. It needs only the OS's own C library for memory, threads and sockets, imported
dynamically by the linked program. Everything is `extern "C"` and named `hb_*`. A thin `os` module holds
the platform calls (Unix today). `habibi-rt-static` wraps it with an allocator and panic handler and builds
`libhabibi_rt.a` (`cargo build --profile rt -p habibi-rt-static`).

## Linker (`habibi-link`)

Built on the `object` crate. It reads objects and archives (pulling only needed members), resolves symbols,
merges sections, builds PLT/GOT entries for dynamic imports, applies relocations and writes an ELF with
`PT_INTERP`, `PT_DYNAMIC` and `DT_NEEDED`. `_start` goes through glibc's `__libc_start_main`.

## Targets

| Target | Status |
|---|---|
| linux/amd64 | objects, link and run all tested |
| linux/arm64 | ELF linking tested under QEMU with the real arm64 glibc (`cross.rs`, with a C stand-in for the runtime) |
| windows/amd64 | PE32+ linker; the real Rust runtime (heap, console, threads, time) runs the example programs under Wine in CI. Never run on real Windows. File, process and socket builtins are not implemented on Windows |
| freebsd/amd64 | ELF linker; `hello` runs in a FreeBSD VM in CI |
| macos/arm64 | Mach-O writer; structure and code-signature hashes tested, llvm-objdump parses it. The examples run on a macOS runner in CI |

Only the x86-64 Linux Rust standard library is installed in the development environment, so runtimes for
other targets have not been built.
