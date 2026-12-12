# The Habibi++ IR specification

Habibi++ has two intermediate representations in the `habibi-ir` crate. Both are plain Rust data with
serde, so any language can read and write them as JSON.

| Layer | Made by | Read by | Use it to |
|---|---|---|---|
| **HIR** (`hir.rs`) | `habibi-sem` | plugins, `habibi-lower`, your backends | lint, rewrite, translate to another language |
| **LIR** (`lir.rs`) | `habibi-lower` | `habibi-cranelift`, your backends | generate machine code for a new CPU or format |

```
habibi file.habibi --emit-ir     →  file.hir.json   (after all plugins ran)
habibi file.habibi --emit-lir    →  file.lir.json
habibi schema                    →  JSON Schema of HirModule, PluginRequest, PluginResponse
```

`docs/hir.schema.json` is the checked-in output of `habibi schema`. The Rust definitions are the source
of truth; in case of doubt read `crates/habibi-ir/src/hir.rs`.

## JSON conventions

Serde's default "externally tagged" form. A unit variant is a string (`"Nil"`), a variant with data is a
one-key object (`{"Int": 5}`, `{"Call": {"callee": {...}, "args": [...]}}`). Structs are objects with the
Rust field names. A `Span` is `{ "file_id": 0, "line": 3, "col": 5, "len": 4 }`, lines and columns start at 1.
`file_id` indexes `SourceMap.files`.

## HIR

### Module

```
HirModule {
  name, niyyah, niyyah_span: Span?, span,   // niyyah_span is null when the file had no Niyyah
  comments:   [Comment{text, span}],        // kept so lint plugins can read them
  records:    [RecordDef{name, fields: [Field{name, ty}], repr_c, span}],
  foreign:    [ForeignFn{lib, name, params, ret, variadic, span}],  // AjnabiFn declarations
  funcs:      [FnDef{name, params, ret, body, is_async, span, end_line}],
  main:       [Stmt],                       // the Bismillah ... Alhamdulillah block
  humility_ms: u64,                         // startup pause (NazarShield raises it)
  imports:    [Import{path, interface}],   // transitive imports, signatures only
  library:    bool                          // imported file: no main block
}
```

Names of locals and functions are already unique within their scope: `x.0`, `x.1`, `fn.name` style
suffixes come from the checker. Strip everything from the first `.` for a display name.

### Types (`Ty`)

`Int` (64-bit), `Int32`, `Float` (f64), `Float32`, `Bool`, `Str`, `CStr` (C string, only for FFI), `Ptr`
(opaque C pointer), `Void`, `Nil` (the type of the `nil` literal), `Opt(T)` (`?T`), `List(T)`, `Task(T)`
(result of an `async` call), `Rec(name)`.

Every `Expr` carries `{ ty, span, kind }`. The checker has already inserted all conversions, so a backend
never guesses: `Convert` (int to float, int32 to int, ...), `ToStr` (inside string building), `ToCStr`
(string to C string for FFI), `Some`/`Unbox` (wrap/unwrap `?T`).

### Expressions (`ExprKind`)

| Kind | Meaning |
|---|---|
| `Int(i64)` `Float(f64)` `Bool` `Str` `Nil` | literals |
| `Local(name)` `Global(name)` | variable read |
| `Call{callee, args}` | `callee` is `User(fn)`, `Builtin(name)` or `Foreign(c_name)` |
| `Spawn{func, args}` | start an `async` function, yields a `Task` |
| `Await(e)` | wait for a task and take its result (raises its error) |
| `Parallel([e])` | wait for all tasks in the list |
| `New{record, fields}` | construct a record; fields in declaration order |
| `Field{object, index}` | record field by position |
| `Index{list, index}` | list element, bounds-checked |
| `Binary{op, lhs, rhs}` | `Add Sub Mul Div Mod Eq Ne Lt Le Gt Ge And Or`; `And`/`Or` short-circuit |
| `Unary{op, operand}` | `Neg`, `Not` |
| `Convert` `ToStr` `ToCStr` `Some` `Unbox` | inserted by the checker, see above |
| `Concat([e])` | string building: every part is already a `Str` |
| `List([e])` | list literal |
| `Wallah(e)` | assertion on a value: if it is a lie the program dies with exit code 86 |
| `Wasta(e)` | `e withWasta`: errors inside are swallowed |

Integer `/` and `%` truncate toward zero. Division by zero raises an error (`Haram`, see HaramPolice)
unless under `Wasta`, where the `WastaPass` plugin has already rewritten them to `vipdiv` / `vipmod`
builtins that yield 0.

### Builtins (`Callee::Builtin`)

`YallaSay` (print + newline), `Sawal` (prompt, read line), `ChillHabibi` (sleep ms), `BargainDown`,
`Naseeb` (random float), `Dice(n)`, `HabibiComeToPort`, `len`, `toInt` (raises on bad text), `Mabrook`,
`shout`, `whisper`, `slice`, `split`, `join`, `echo`, `has`, `push`, `TrustButVerify` (assert),
`eval`, `vipdiv`, `vipmod`, `vipeval`. Bools print as `Halal` / `Haram`; floats print as the shortest text
that reads back the same (`3.0`, `2.5`, `1e+16`).

### Statements (`StmtKind`)

`Let{name, ty, constant, global, init}`, `Assign{target, op, value}` (`op` is `Set` or a compound operator),
`If{arms: [(cond, body)], otherwise}`, `While`, `ForRange{var, from, to, body}` (half-open: `from` up to but
not including `to`), `ForIn{var, list, body}`, `Repeat{count, body}`, `Break`, `Continue`, `Return(Option)`,
`Raise(msg)`, `Try{body, catch: Option<Catch{var, body}>, finally, swallow}`, `Wasta(body)`, `Scope(body)`,
`Expr(e)`, `Bukra(text)`, `Assert{cond, why}`.

### Semantics a backend must honour

* **Errors** are not exceptions in the machine model: `Raise` sets a pending error; `Try` observes it.
  Languages with exceptions can map them 1:1 (see the Python example). `Try.catch` gets the message string.
* **Tasks** run concurrently. `Spawn` may start a thread; `Await` joins it and re-raises its error. The
  checker already forbids tasks touching mutable globals.
* **Strings** are immutable byte strings. **Records** and **lists** are reference types. A target with a
  garbage collector can ignore reference counting entirely.
* **`Opt(T)`**: `nil` and `Some(x)`. `Unbox` appears only where the checker proved the value is not `nil`.
* **`Foreign` calls** follow the C ABI of the target. `Int`/`Int32`/`Float`/`Float32`/`Bool`/`Ptr`/`CStr` only.

## LIR

A `LirModule` is: `procs`, `data` (NUL-terminated string literals), `globals`, `layouts`,
`runtime_imports` (every `hb_*` it calls, with signatures), `ajnabi_imports` (C functions with library stem)
`extern_procs` (procedures of other modules that it calls) and `needed_libs`. A call to a `variadic` C function
supplies more arguments than the import's `params`; the code generator uses an indirect call with the call site's signature.

A `LirProc` has typed parameters, mutable stack `locals`, and `blocks` (entry is `blocks[0]`). Each block is
`insts` plus one `Terminator` (`Br`, `BrIf`, `Ret`, `Unreachable`). Registers are written once. Types are
`I8` (bool/byte), `I32`, `I64`, `F32`, `F64`, `Ptr`.

| Instruction | Meaning |
|---|---|
| `ConstInt` `ConstFloat` | constants |
| `DataAddr` `GlobalAddr` `FuncAddr` | address of a literal, a global, a procedure |
| `Copy` `Bin` `ICmp` `FCmp` `Convert` | arithmetic. `Convert` rules are in the doc comment in `lir.rs` |
| `LoadLocal` `StoreLocal` | stack slot access |
| `Load` `Store` | `base + offset` memory access |
| `Call{callee}` | `Internal(name)`, `Runtime(hb_*)`, or `Ajnabi{lib, symbol}` |
| `Retain` `Release` | reference counting (null-safe) |
| `ErrFlag` | read the thread-local pending-error flag; used with `BrIf` after any call that can fail |

Procedures are named `fn.<name>` (functions), `task.<name>` (task thunks); the exported `main` is the entry.

### The runtime ABI

Generated code calls `extern "C"` functions named `hb_*`, defined in `habibi-rt` and shipped as
`libhabibi_rt.a`. `P` below is a pointer to a heap object. Heap values have an atomic reference count.

| Group | Functions |
|---|---|
| Strings | `hb_str_lit(ptr,len)->P` `hb_str_concat(a,b)->P` `hb_str_eq` `hb_str_cmp` `hb_str_len` `hb_str_to_cstr(s)->*u8` `hb_str_from_int/bool/float` `hb_str_to_int` `hb_upper` `hb_lower` `hb_slice` `hb_split` `hb_join_text` `hb_has` `hb_echo` |
| Records, lists | `hb_alloc_record(slots, managed_mask)` `hb_alloc_list(managed)` `hb_len` `hb_get(x,i,retain)` `hb_set` `hb_set_ref` `hb_push` `hb_push_ref` (+ `_float` variants) |
| Memory | `hb_retain(x)->P` `hb_release(x)` `hb_collect_cycles()` `hb_live_objects()` `hb_report()` |
| Errors | `hb_error_set(msg)` `hb_error_check()->u8` `hb_error_clear()->P` `hb_raise` `hb_error_restore` `hb_uncaught()->!` `hb_kaffarah_panic(what)->!` `hb_relax_skip()` |
| Tasks | `hb_spawn(task, fn)` `hb_await` `hb_join_all` `hb_join` |
| Math | `hb_div_int` `hb_mod_int` `hb_div_float` (zero-checked; raise) |
| Fun builtins | `hb_println` `hb_read_line` `hb_sleep_ms` `hb_bargain` `hb_naseeb` `hb_dice` `hb_mabrook` `hb_bukra` `hb_distrust` `hb_serve_port` `hb_to_int` `hb_wasta` `hb_nothing` `hb_str_or_nothing` |

The exact signatures are the `extern "C"` declarations in `crates/habibi-rt/src/lib.rs`; the LIR module's
`runtime_imports` lists the ones a given program uses.

## Writing a backend

### A different language (HIR → anything)

1. `habibi check prog.habibi --emit-ir` gives you `prog.hir.json`.
2. Deserialize with the `habibi-ir` crate (`serde_json::from_str::<HirModule>`) or any JSON parser.
3. Walk `funcs` and `main`. `habibi_ir::visit` has read-only and mutating visitors.
4. Refuse what you cannot support, with the span's line number.

`crates/habibi-ir/examples/hir_to_python.rs` is a complete backend of about 250 lines. It is run in CI and
compared with the native build on `examples/python_backend.habibi`:

```
habibi check examples/python_backend.habibi --emit-ir
cargo run -p habibi-ir --example hir_to_python -- examples/python_backend.hir.json | python3
```

### A new machine target (LIR → object code)

`habibi-cranelift` turns LIR into a relocatable object for a `Target`. A target needs three pieces:

1. **Code generation.** If Cranelift supports the CPU, add a case to `Target::parse` and the ISA/object
   format selection in `crates/habibi-cranelift/src/lib.rs`. Otherwise write your own consumer of
   `LirModule`: it is about 20 instruction kinds with no hidden state.
2. **Linking.** `habibi-link` takes objects plus `libhabibi_rt.a`. Add a `Target` variant, then a writer for the
   container format (`elf.rs`, `pe.rs` and `macho.rs` are the examples) or reuse one. `library_file(stem, os)`
   in `lir.rs` maps library stems such as `m` to names like `libm.so.6`.
3. **Runtime.** `habibi-rt` is `no_std` and needs only memory, threads, time and file/socket primitives from
   the OS. Platform code lives in `crates/habibi-rt/src/os.rs`. Build the static library with
   `cargo build --profile rt -p habibi-rt-static --target <triple>`.

Finally register the target in `crates/habibi-cli/src/platform.rs` (its `PLATFORMS` table feeds
`habibi targets`, `--os`, `--cpu`) and add a CI job. For a target that does not need a linker (for example
WebAssembly or a VM), skip step 2 and have the CLI call your backend instead of `habibi-link`.
