# Security policy

Habibi++ is experimental software. Please do not use it for anything safety-critical.

## Reporting a vulnerability

Use GitHub's private vulnerability reporting on the repository (Security tab, "Report a vulnerability")
at https://github.com/habibilang. Please do not open a public issue for a memory-safety bug, a linker or
runtime exploit, or a way to escape `wasta`/plugin boundaries.

Include the smallest `.hb` program that triggers it, the output of `habibi --version` if available,
and your OS and CPU.

## Scope

In scope: the compiler, the built-in linker, the runtime (`habibi-rt`), and generated code.
Known gaps are listed in the README fine print (no stack-overflow guard, FFI is unchecked by design,
`wasta` disables rules on purpose). Plugins run with your privileges, so only run plugins you trust.
