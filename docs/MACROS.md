# Macros

Token-level macros expanded before the parser (`crates/habibi-ler/src/macros.rs`).

```
macro swap(a, b) {
    habibi $$t = $a
    $a = $b
    $b = $$t
}
swap!(x, y)
```

| form | meaning |
|---|---|
| `macro name(a, b, rest...) { body }` / `name!(args)` | define / call; `rest...` takes the remaining arguments |
| `$x` | the argument `x` |
| `$$name` | a fresh identifier per expansion (hygiene) |
| `$cat(a, b)` | build an identifier from parts (bare parameter names stand for their argument) |
| `$str(x)` | the argument as a string literal |
| `$len(list)` | number of arguments in a variadic |
| `$for item[, i] in list { ... }` | repeat for each argument |

Prelude: `stringify!`, `swap!`, `check!`, `dbg!`, `assert_eq!`. Built in: `@derive(debug, eq, json)`
before a `HabibiType`, and `select! { recv T ch as v {..} send T ch value {..} closed T ch {..}
timeout ms {..} default {..} }`. Macros are visible in files that import the file defining them.
Limits: expansion depth 48, 4M tokens. Errors point at the call site. Known gap: code inside
`select!` arms reports the `select!` position.
