| benchmark | what | Habibi++ | C -O2 | Node | Python* |
|---|---|---|---|---|---|
| fib | fib(35), recursion | **0.08s** | 0.02s | 0.13s | 1.11s |
| loop | 300M iterations int arithmetic | **0.34s** | 0.31s | 0.55s | 22.48s |
| floats | 50M float iterations + sqrt | **0.66s** | 0.76s | 0.82s | 4.75s |
| strings | 20k concats + 300k int→text | **0.06s** | 0.02s | 0.04s | 0.07s |
| lists | 10M push + 2 passes | **0.12s** | 0.08s | 0.46s | 2.23s |
| maps | 1M int + 200k text keys | **0.21s** | — | 0.29s | 0.49s |
| sort | sort 2M ints | **0.15s** | 0.36s | 0.28s | 1.09s |
| trees | binary trees depth 18 ×20 (allocation) | **0.46s** | — | 0.73s | — |
| nbody | 20M two-body steps (record fields) | **0.57s** | 0.47s | 0.59s | — |
| sieve | sieve to 20M (list of bool) | **0.32s** | 0.11s | 0.97s | — |
| mandel | mandelbrot 800×600 | **0.15s** | 0.08s | 0.12s | — |
| words | split/join/count 300k words | **0.09s** | — | 0.14s | — |
