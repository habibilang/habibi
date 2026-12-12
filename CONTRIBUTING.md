# Contributing

Repository: https://github.com/habibilang/habibi

Thank you habibi. A few ground rules:

* **Jokes:** universal English and globally known Islamic or habibi memes only. No obscure Arabic, no regional slang.
* **Code:** `cargo fmt`, `cargo clippy`, and `cargo test` (build the runtime first:
  `cargo build --profile rt -p habibi-rt-static`).
* **New `hb_*` runtime functions** go in `crates/habibi-rt`, with a test in `crates/habibi-rt/tests`.
* **New demos** go in `examples/demos` with a golden line in `crates/habibi-cli/tests/e2e.rs`.
* **Fuzzing:** for compiler or runtime changes also run `python3 tools/fuzz/progfuzz.py 100 1` (see [docs/TESTING.md](docs/TESTING.md)).
* **Honesty:** if you could not run something (a target, an emulator), say so in the pull request and in the README table.

## Layout

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). The short version: `habibi-ler` → `habibi-sem` → `habibi-plugins` →
`habibi-lower` → `habibi-cranelift` → `habibi-link`, with `habibi-rt` linked into every program.
