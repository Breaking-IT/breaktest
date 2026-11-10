## Startup (one VM, one user; median)

| engine | process start → first result | engine init + compile | first run | second run | RSS |
|---|---:|---:|---:|---:|---:|
| rust | 3.4 ms | 29 µs | 2.58 µs | 0.79 µs | 2.1 MB |
| quickjs | 3.5 ms | 247 µs | 17 µs | 4.17 µs | 3.1 MB |
| luau-jit | 4.7 ms | 806 µs | 12 µs | 2.29 µs | 5.1 MB |
| luau | 4.5 ms | 539 µs | 12 µs | 2.83 µs | 4.7 MB |
| v8 | 5.8 ms | 1.4 ms | 56 µs | 14 µs | 11.5 MB |
| v8-jitless | 5.5 ms | 1.4 ms | 53 µs | 12 µs | 11.5 MB |
| groovy | 612.5 ms | 490.5 ms | 76.8 ms | 851 µs | 170.9 MB |

## Memory, 1000 users, script `iban` (4 worker threads)

| engine | isolation | RSS after first run | RSS after 20 more | peak RSS | per user | create per user |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 2.7 MB | 2.9 MB | 3.0 MB | 884 B | 2.36 µs |
| quickjs | a | 187.6 MB | 187.7 MB | 187.7 MB | 190.0 KB | 167 µs |
| quickjs | b | 67.3 MB | 67.4 MB | 67.4 MB | 66.9 KB | 133 µs |
| quickjs | c | 4.3 MB | 4.3 MB | 4.3 MB | 2.3 KB | 5.49 µs |
| luau-jit | a | 644.8 MB | 644.8 MB | 676.2 MB | 657.3 KB | 472 µs |
| luau-jit | b | 31.8 MB | 39.6 MB | 40.0 MB | 37.6 KB | 185 µs |
| luau-jit | c | 8.7 MB | 9.3 MB | 9.3 MB | 6.5 KB | 6.68 µs |
| luau | a | 612.0 MB | 612.0 MB | 643.4 MB | 623.7 KB | 313 µs |
| luau | b | 13.4 MB | 20.5 MB | 20.5 MB | 18.1 KB | 11 µs |
| luau | c | 7.9 MB | 8.3 MB | 8.3 MB | 5.6 KB | 6.54 µs |
| v8 | a | 1.05 GB | 1.12 GB | 1.12 GB | 1.1 MB | 552 µs |
| v8 | b | 222.2 MB | 237.8 MB | 238.1 MB | 238.6 KB | 212 µs |
| v8 | c | 18.3 MB | 31.0 MB | 31.4 MB | 26.9 KB | 18 µs |
| v8-jitless | a | 1.05 GB | 1.08 GB | 1.08 GB | 1.1 MB | 405 µs |
| v8-jitless | b | 220.8 MB | 236.6 MB | 236.8 MB | 237.4 KB | 224 µs |
| v8-jitless | c | 17.1 MB | 24.3 MB | 24.8 MB | 20.0 KB | 9.19 µs |
| groovy | jvm | 190.4 MB | 298.9 MB | 303.8 MB | 150.3 KB | 170 µs |

## Memory, 5000 users, script `iban` (4 worker threads)

| engine | isolation | RSS after first run | RSS after 20 more | peak RSS | per user | create per user |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 3.7 MB | 4.1 MB | 4.1 MB | 425 B | 1.37 µs |
| quickjs | a | 924.7 MB | 924.8 MB | 924.8 MB | 189.0 KB | 185 µs |
| quickjs | b | 320.8 MB | 320.9 MB | 320.9 MB | 65.3 KB | 164 µs |
| quickjs | c | 5.4 MB | 5.4 MB | 5.4 MB | 678 B | 3.85 µs |
| luau-jit | a | 1.82 GB | 1.81 GB | 2.35 GB | 378.3 KB | 755 µs |
| luau-jit | b | 125.8 MB | 160.6 MB | 160.6 MB | 32.3 KB | 177 µs |
| luau-jit | c | 9.9 MB | 10.1 MB | 10.1 MB | 1.5 KB | 2.80 µs |
| luau | a | 2.60 GB | 2.57 GB | 2.65 GB | 537.4 KB | 434 µs |
| luau | b | 38.6 MB | 69.5 MB | 69.8 MB | 13.6 KB | 6.31 µs |
| luau | c | 9.5 MB | 9.6 MB | 9.6 MB | 1.4 KB | 3.03 µs |
| v8 | a | 2.66 GB | 2.59 GB | 4.47 GB | 541.8 KB | 874 µs |
| v8 | b | 1014.1 MB | 1.10 GB | 1.10 GB | 229.4 KB | 219 µs |
| v8 | c | 30.7 MB | 40.7 MB | 41.2 MB | 7.4 KB | 2.64 µs |
| v8-jitless | a | 4.09 GB | 3.98 GB | 4.45 GB | 833.9 KB | 628 µs |
| v8-jitless | b | 1009.9 MB | 1.08 GB | 1.08 GB | 224.7 KB | 223 µs |
| v8-jitless | c | 24.3 MB | 25.5 MB | 25.9 MB | 4.2 KB | 3.28 µs |
| groovy | jvm | 211.3 MB | 411.0 MB | 414.9 MB | 52.2 KB | 55 µs |

## Memory, 1000 users, script `glue` (4 worker threads)

| engine | isolation | RSS after first run | RSS after 20 more | peak RSS | per user | create per user |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 3.8 MB | 4.2 MB | 4.2 MB | 2.2 KB | 111 µs |
| quickjs | b | 64.8 MB | 65.0 MB | 65.0 MB | 64.4 KB | 244 µs |
| quickjs | c | 4.8 MB | 5.4 MB | 5.4 MB | 3.4 KB | 191 µs |
| luau-jit | b | 32.0 MB | 32.4 MB | 32.4 MB | 30.2 KB | 219 µs |
| luau-jit | c | 8.8 MB | 8.8 MB | 8.8 MB | 6.1 KB | 153 µs |
| luau | b | 13.5 MB | 14.3 MB | 14.3 MB | 11.7 KB | 160 µs |
| luau | c | 8.5 MB | 8.6 MB | 8.6 MB | 5.8 KB | 146 µs |
| v8 | b | 237.2 MB | 443.5 MB | 444.6 MB | 449.2 KB | 249 µs |
| v8 | c | 28.6 MB | 42.2 MB | 42.6 MB | 38.4 KB | 232 µs |
| v8-jitless | b | 239.1 MB | 239.3 MB | 239.8 MB | 240.2 KB | 234 µs |
| v8-jitless | c | 24.3 MB | 24.4 MB | 24.9 MB | 20.1 KB | 35 µs |
| groovy | jvm | 286.7 MB | 1.99 GB | 2.02 GB | 1.9 MB | 183 µs |

## Memory, 5000 users, script `glue` (4 worker threads)

| engine | isolation | RSS after first run | RSS after 20 more | peak RSS | per user | create per user |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 5.0 MB | 5.3 MB | 5.3 MB | 681 B | 94 µs |
| quickjs | b | 303.9 MB | 304.6 MB | 304.6 MB | 61.9 KB | 259 µs |
| quickjs | c | 6.4 MB | 6.7 MB | 6.7 MB | 963 B | 148 µs |
| luau-jit | b | 118.3 MB | 120.8 MB | 120.8 MB | 24.2 KB | 232 µs |
| luau-jit | c | 10.2 MB | 10.2 MB | 10.2 MB | 1.5 KB | 147 µs |
| luau | b | 35.9 MB | 38.0 MB | 38.1 MB | 7.2 KB | 153 µs |
| luau | c | 9.6 MB | 9.6 MB | 9.6 MB | 1.4 KB | 137 µs |
| v8 | b | 1.18 GB | 2.10 GB | 2.10 GB | 438.9 KB | 244 µs |
| v8 | c | 35.0 MB | 43.4 MB | 43.8 MB | 7.9 KB | 27 µs |
| v8-jitless | b | 1.19 GB | 1.19 GB | 1.19 GB | 248.9 KB | 241 µs |
| v8-jitless | c | 25.4 MB | 25.8 MB | 26.3 MB | 4.3 KB | 28 µs |
| groovy | jvm | 307.6 MB | 2.35 GB | 2.38 GB | 461.4 KB | 79 µs |

## Throughput, script `iban`

| engine | isolation | runs/s, 1 thread | time per run | p50 | p99 | runs/s, 8 threads | CPU per run, 8 threads |
|---|---:|---:|---:|---:|---:|---:|---:|
| rust | c | 2448368 | 0.41 µs | 0.42 µs | 0.54 µs | 12835611 | 0.62 µs |
| quickjs | b | 227034 | 4.40 µs | 4.29 µs | 7.21 µs | 1886163 | 4.15 µs |
| quickjs | c | 357033 | 2.80 µs | 2.67 µs | 3.58 µs | 2358362 | 3.31 µs |
| luau-jit | b | 421101 | 2.37 µs | 2.46 µs | 9.29 µs | 3971738 | 2.00 µs |
| luau-jit | c | 662057 | 1.51 µs | 1.38 µs | 4.42 µs | 4642230 | 1.70 µs |
| luau | b | 544091 | 1.84 µs | 1.71 µs | 5.54 µs | 4020414 | 1.96 µs |
| luau | c | 584170 | 1.71 µs | 1.54 µs | 4.71 µs | 4219854 | 1.89 µs |
| v8 | b | 984305 | 1.02 µs | 1.00 µs | 1.38 µs | 9397132 | 0.85 µs |
| v8 | c | 2025094 | 0.49 µs | 0.50 µs | 0.67 µs | 13904264 | 0.57 µs |
| v8-jitless | b | 580069 | 1.72 µs | 1.67 µs | 3.54 µs | 4736531 | 1.69 µs |
| v8-jitless | c | 703250 | 1.42 µs | 1.38 µs | 1.88 µs | 4993110 | 1.60 µs |
| groovy | jvm | 803080 | 1.25 µs | 1.08 µs | 2.12 µs | 750159 | 11 µs |

## Throughput, script `iban-bigint`

| engine | isolation | runs/s, 1 thread | time per run | p50 | p99 | runs/s, 8 threads | CPU per run, 8 threads |
|---|---:|---:|---:|---:|---:|---:|---:|
| quickjs | b | 266869 | 3.75 µs | 3.29 µs | 5.50 µs | 2029843 | 3.90 µs |
| quickjs | c | 479455 | 2.09 µs | 2.00 µs | 2.62 µs | 2350827 | 3.38 µs |
| v8 | b | 1205610 | 0.83 µs | 0.79 µs | 1.12 µs | 10799453 | 0.74 µs |
| v8 | c | 2114768 | 0.47 µs | 0.46 µs | 0.62 µs | 15106924 | 0.53 µs |
| v8-jitless | b | 815329 | 1.23 µs | 1.04 µs | 1.42 µs | 6826787 | 1.17 µs |
| v8-jitless | c | 1061710 | 0.94 µs | 0.92 µs | 1.38 µs | 7319793 | 1.09 µs |

## Throughput, script `glue`

| engine | isolation | runs/s, 1 thread | time per run | p50 | p99 | runs/s, 8 threads | CPU per run, 8 threads |
|---|---:|---:|---:|---:|---:|---:|---:|
| rust | c | 17920 | 56 µs | 54 µs | 77 µs | 73605 | 107 µs |
| quickjs | b | 9696 | 103 µs | 103 µs | 264 µs | 15140 | 493 µs |
| quickjs | c | 10419 | 96 µs | 94 µs | 120 µs | 16314 | 469 µs |
| luau-jit | b | 7469 | 134 µs | 127 µs | 201 µs | 50567 | 158 µs |
| luau-jit | c | 7676 | 130 µs | 126 µs | 157 µs | 48630 | 162 µs |
| luau | b | 7717 | 130 µs | 128 µs | 202 µs | 42300 | 188 µs |
| luau | c | 7623 | 131 µs | 128 µs | 208 µs | 47307 | 168 µs |
| v8 | b | 39730 | 25 µs | 24 µs | 32 µs | 296972 | 27 µs |
| v8 | c | 43292 | 23 µs | 23 µs | 58 µs | 303719 | 26 µs |
| v8-jitless | b | 35350 | 28 µs | 28 µs | 36 µs | 274527 | 29 µs |
| v8-jitless | c | 38689 | 26 µs | 26 µs | 37 µs | 277628 | 29 µs |
| groovy | jvm | 22057 | 45 µs | 45 µs | 60 µs | 165480 | 48 µs |

## Fixed load: 1000 users, each runs `iban` once per second

| engine | isolation | runs/s | CPU per run | CPU (of one core) | RSS | late ticks |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 1000 | 7.94 µs | 0.8% | 2.6 MB | 0 |
| quickjs | b | 1000 | 35 µs | 3.5% | 67.4 MB | 0 |
| quickjs | c | 1000 | 19 µs | 1.9% | 4.3 MB | 0 |
| luau-jit | b | 1000 | 26 µs | 2.6% | 41.8 MB | 0 |
| luau-jit | c | 1000 | 20 µs | 2.0% | 9.0 MB | 0 |
| luau | b | 1000 | 25 µs | 2.5% | 20.5 MB | 0 |
| luau | c | 1000 | 21 µs | 2.1% | 8.2 MB | 0 |
| v8 | b | 1000 | 23 µs | 2.3% | 212.8 MB | 0 |
| v8 | c | 1000 | 14 µs | 1.4% | 37.4 MB | 0 |
| v8-jitless | b | 1000 | 23 µs | 2.3% | 214.5 MB | 0 |
| v8-jitless | c | 1000 | 20 µs | 2.0% | 20.7 MB | 0 |
| groovy | jvm | 1001 | 71 µs | 7.1% | 276.8 MB | 0 |

## Fixed load: 5000 users, each runs `iban` once per second

| engine | isolation | runs/s | CPU per run | CPU (of one core) | RSS | late ticks |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 5000 | 3.52 µs | 1.8% | 3.8 MB | 0 |
| quickjs | b | 5000 | 23 µs | 11.3% | 320.4 MB | 0 |
| quickjs | c | 5000 | 12 µs | 6.2% | 5.4 MB | 0 |
| luau-jit | b | 5000 | 16 µs | 7.8% | 151.3 MB | 4 |
| luau-jit | c | 5000 | 9.32 µs | 4.7% | 10.1 MB | 0 |
| luau | b | 5000 | 13 µs | 6.7% | 80.1 MB | 0 |
| luau | c | 5000 | 11 µs | 5.5% | 9.3 MB | 0 |
| v8 | b | 5000 | 10 µs | 5.1% | 983.8 MB | 0 |
| v8 | c | 5001 | 3.88 µs | 1.9% | 40.2 MB | 0 |
| v8-jitless | b | 5000 | 20 µs | 9.9% | 1.12 GB | 0 |
| v8-jitless | c | 5000 | 8.59 µs | 4.3% | 25.3 MB | 0 |
| groovy | jvm | 5002 | 10 µs | 5.1% | 269.2 MB | 0 |

## Fixed load: 1000 users, each runs `glue` once per second

| engine | isolation | runs/s | CPU per run | CPU (of one core) | RSS | late ticks |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 1000 | 198 µs | 19.8% | 3.4 MB | 0 |
| quickjs | b | 1000 | 374 µs | 37.4% | 64.5 MB | 0 |
| quickjs | c | 1000 | 304 µs | 30.4% | 4.0 MB | 0 |
| luau-jit | b | 1000 | 465 µs | 46.5% | 32.0 MB | 25 |
| luau-jit | c | 1000 | 360 µs | 36.0% | 8.5 MB | 0 |
| luau | b | 1000 | 392 µs | 39.2% | 14.4 MB | 0 |
| luau | c | 1000 | 378 µs | 37.8% | 6.9 MB | 0 |
| v8 | b | 1000 | 168 µs | 16.8% | 257.8 MB | 0 |
| v8 | c | 1000 | 111 µs | 11.1% | 42.0 MB | 0 |
| v8-jitless | b | 1000 | 128 µs | 12.8% | 237.1 MB | 0 |
| v8-jitless | c | 1000 | 110 µs | 11.0% | 24.2 MB | 0 |
| groovy | jvm | 1000 | 142 µs | 14.2% | 195.8 MB | 0 |

## Fixed load: 5000 users, each runs `glue` once per second

| engine | isolation | runs/s | CPU per run | CPU (of one core) | RSS | late ticks |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 5000 | 100 µs | 49.8% | 4.7 MB | 0 |
| quickjs | b | 5000 | 111 µs | 55.5% | 303.7 MB | 0 |
| quickjs | c | 5000 | 121 µs | 60.7% | 5.9 MB | 0 |
| luau-jit | b | 5001 | 144 µs | 71.9% | 121.0 MB | 0 |
| luau-jit | c | 5000 | 143 µs | 71.3% | 8.0 MB | 0 |
| luau | b | 5000 | 149 µs | 74.4% | 39.0 MB | 0 |
| luau | c | 5000 | 144 µs | 71.9% | 9.7 MB | 0 |
| v8 | b | 5000 | 94 µs | 46.8% | 1.21 GB | 0 |
| v8 | c | 5000 | 82 µs | 41.0% | 42.5 MB | 0 |
| v8-jitless | b | 5000 | 72 µs | 36.1% | 1.19 GB | 41 |
| v8-jitless | c | 5001 | 86 µs | 43.0% | 25.9 MB | 0 |
| groovy | jvm | 5002 | 63 µs | 31.5% | 328.8 MB | 0 |

