# Plugins

A plugin is a pass over the typed IR ([HIR](HIR.md)). It can **report diagnostics** (warnings, hints,
errors that stop the build) and **rewrite the program**. The built-in rules are plugins too:

| Plugin | Does |
|---|---|
| `NiyyahValidator` | no `Niyyah` → `WajibError` |
| `WastaPass` | under `withWasta`, `/`, `%` and `eval` become their `vip*` forms |
| `HaramPolice` | the Fiqh linter: unused variables, constant division by zero, `bukra`, `eval`, long functions, deep nesting, TODOs, unguarded C calls, never-reassigned `habibi` |
| `NazarShield` | bragging comments add a humility pause |

Order: built-ins, then every `--plugin` in command-line order. Each plugin sees the previous one's output.

Diagnostic levels: `Wajib` and `Haram` are errors (build stops, exit 1); `Makruh` is a warning; `Sunnah` is a
hint. `--strict-fiqh` is passed to plugins as a flag so they can match.

## 1. Any language: the JSON protocol

A plugin is an executable. The compiler writes **one JSON object to its stdin** and reads **one JSON
object from its stdout**.

Request:

```json
{ "protocol": 1, "strict_fiqh": false,
  "sources": { "files": ["prog.habibi"] },
  "module": { "...": "a HirModule, see HIR.md" } }
```

Response (both fields are optional):

```json
{ "module": { "...": "the rewritten HirModule. Omit to keep it unchanged" },
  "diagnostics": [
    { "level": "Makruh", "label": "OPTIONAL HEADING", "message": "text",
      "span": { "file_id": 0, "line": 3, "col": 5, "len": 4 } } ] }
```

`level` is `Wajib`, `Haram`, `Makruh` or `Sunnah`. `span` may be `null` for module-wide messages. stderr is
shown to the user. A non-zero exit code fails the build. The full schema is `habibi schema`
(also `docs/hir.schema.json`).

Run it: `habibi build prog.habibi --plugin ./my-plugin`. `--plugin` takes a command line: a program and
arguments split on whitespace (`--plugin "node lint.js --loud"`). A `.py` file runs under `python3`, a `.js`
file under `node`; anything else is executed directly. Repeat the flag for several plugins.

### Examples

* `examples/plugins/secret_police.py`: lint only. Finds string literals by walking the JSON, errors on
  "password", warns on SHOUTING.
  `habibi check prog.habibi --plugin examples/plugins/secret_police.py`
* `examples/plugins/mashallah.py`: rewrites the module. Appends " Mashallah!" to every `YallaSay` string.
  `habibi run examples/hello.habibi --plugin examples/plugins/mashallah.py`
* `crates/habibi-plugins/examples/stats_plugin.rs`: the same protocol in Rust, depending only on
  `habibi-ir`. `cargo build -p habibi-plugins --example stats_plugin`, then
  `--plugin target/debug/examples/stats_plugin`.

A minimal plugin, in full:

```python
#!/usr/bin/env python3
import json, sys
req = json.load(sys.stdin)
print(json.dumps({"diagnostics": [
    {"level": "Sunnah", "message": f"{len(req['module']['funcs'])} functions, nice", "span": None}]}))
```

Tips: the compiler may add fields to the HIR later, so copy the module back unchanged except for what you
edit; check `request["protocol"]`; keep plugins deterministic, because the compiled-module cache is keyed on
the HIR your plugin produced.

## 2. Rust: the `Plugin` trait

```rust
use habibi_ir::{diag::{Diagnostic, Level}, hir::*, visit::*};
use habibi_plugins::{Options, Pipeline, Plugin};

struct Superstition;
impl Plugin for Superstition {
    fn name(&self) -> &str { "Superstition" }
    fn run(&self, m: &mut HirModule, diags: &mut Vec<Diagnostic>) {
        // walk m, push diagnostics, mutate m
    }
}

let pipeline = Pipeline::builtin(&Options::default()).with(Superstition);
pipeline.run(&mut hir, &mut diags);
```

`habibi_ir::visit` provides `Visitor` / `VisitorMut` with `walk_module`, `walk_stmt`, `walk_expr` and the
mutating twins. Override `stmt` or `expr`, then call the `walk_*` function to keep descending.
Runnable example: `cargo run -p habibi-plugins --example in_process` (bans the number 13).

To make your own `habibi` binary with extra built-in plugins, depend on the workspace crates and call
`Pipeline::builtin(..).with(..)` in your `main`; the CLI's `frontend()` function shows the whole sequence
(parse → check → `to_hir` → pipeline → lower).

## Testing a plugin

Run `habibi check prog.habibi --emit-ir --plugin ./p` and read `prog.hir.json` to see exactly what the
rest of the compiler will receive. The repository's own tests (`crates/habibi-plugins/tests/plugins.rs`,
`crates/habibi-cli/tests/e2e.rs`) show how to assert on diagnostics and on rewritten modules.
