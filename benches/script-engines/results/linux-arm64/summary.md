## Startup (one VM, one user; median)

| engine | process start → first result | engine init + compile | first run | second run | RSS |
|---|---:|---:|---:|---:|---:|
| rust | 330 µs | 21 µs | 1.04 µs | 0.46 µs | 1.8 MB |
| quickjs | 667 µs | 240 µs | 12 µs | 4.12 µs | 3.0 MB |
| luau-jit | 1.4 ms | 796 µs | 6.46 µs | 2.29 µs | 7.2 MB |
| luau | 1.1 ms | 489 µs | 8.08 µs | 2.62 µs | 7.1 MB |
| v8 | 2.3 ms | 1.6 ms | 40 µs | 12 µs | 16.4 MB |
| v8-jitless | 2.3 ms | 1.7 ms | 38 µs | 9.67 µs | 16.3 MB |

## Memory, 1000 users, script `iban` (4 worker threads)

| engine | isolation | RSS after first run | RSS after 20 more | peak RSS | per user | create per user |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 2.2 MB | 2.4 MB | 12.4 MB | 622 B | 0.49 µs |
| quickjs | a | 182.0 MB | 182.0 MB | 181.8 MB | 184.3 KB | 316 µs |
| quickjs | b | 65.2 MB | 65.2 MB | 64.8 MB | 64.7 KB | 165 µs |
| quickjs | c | 4.0 MB | 4.1 MB | 12.4 MB | 2.1 KB | 4.49 µs |
| luau-jit | a | 614.2 MB | 625.4 MB | 631.5 MB | 637.0 KB | 843 µs |
| luau-jit | b | 29.3 MB | 37.1 MB | 36.9 MB | 34.6 KB | 152 µs |
| luau-jit | c | 14.9 MB | 15.4 MB | 15.1 MB | 12.4 KB | 6.72 µs |
| luau | a | 541.3 MB | 552.3 MB | 558.6 MB | 562.2 KB | 410 µs |
| luau | b | 20.0 MB | 26.6 MB | 27.0 MB | 23.9 KB | 10 µs |
| luau | c | 14.8 MB | 15.3 MB | 14.6 MB | 12.3 KB | 6.10 µs |
| v8 | a | 1.01 GB | 1.33 GB | 1.33 GB | 1.4 MB | 839 µs |
| v8 | b | 225.4 MB | 248.6 MB | 247.8 MB | 246.6 KB | 248 µs |
| v8 | c | 33.9 MB | 43.5 MB | 43.9 MB | 36.5 KB | 11 µs |
| v8-jitless | a | 1.00 GB | 1.03 GB | 1.04 GB | 1.0 MB | 684 µs |
| v8-jitless | b | 226.3 MB | 241.1 MB | 240.0 MB | 238.9 KB | 230 µs |
| v8-jitless | c | 21.5 MB | 28.8 MB | 28.2 MB | 21.4 KB | 7.93 µs |

## Memory, 5000 users, script `iban` (4 worker threads)

| engine | isolation | RSS after first run | RSS after 20 more | peak RSS | per user | create per user |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 3.4 MB | 3.4 MB | 12.4 MB | 334 B | 0.47 µs |
| quickjs | a | 897.4 MB | 897.4 MB | 897.3 MB | 183.4 KB | 261 µs |
| quickjs | b | 310.7 MB | 310.7 MB | 310.3 MB | 63.2 KB | 175 µs |
| quickjs | c | 5.2 MB | 5.2 MB | 12.4 MB | 672 B | 3.66 µs |
| luau-jit | a | 1.96 GB | 2.02 GB | 2.05 GB | 422.7 KB | 705 µs |
| luau-jit | b | 104.2 MB | 139.4 MB | 139.9 MB | 27.9 KB | 147 µs |
| luau-jit | c | 16.3 MB | 16.5 MB | 16.2 MB | 2.7 KB | 2.84 µs |
| luau | a | 1.67 GB | 1.73 GB | 1.76 GB | 361.5 KB | 323 µs |
| luau | b | 42.7 MB | 71.1 MB | 73.2 MB | 13.9 KB | 8.16 µs |
| luau | c | 16.1 MB | 16.4 MB | 15.6 MB | 2.7 KB | 3.23 µs |
| v8 | a | 4.96 GB | 5.21 GB | 5.24 GB | 1.1 MB | 1.6 ms |
| v8 | b | 1023.8 MB | 1.12 GB | 1.12 GB | 233.9 KB | 325 µs |
| v8 | c | 41.2 MB | 54.1 MB | 54.5 MB | 9.5 KB | 5.17 µs |
| v8-jitless | a | 4.95 GB | 5.09 GB | 5.10 GB | 1.0 MB | 873 µs |
| v8-jitless | b | 1015.0 MB | 1.09 GB | 1.09 GB | 226.3 KB | 275 µs |
| v8-jitless | c | 28.3 MB | 29.5 MB | 29.0 MB | 4.4 KB | 3.44 µs |

## Memory, 1000 users, script `glue` (4 worker threads)

| engine | isolation | RSS after first run | RSS after 20 more | peak RSS | per user | create per user |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 2.9 MB | 3.1 MB | 12.4 MB | 1.3 KB | 69 µs |
| quickjs | b | 61.9 MB | 61.9 MB | 61.9 MB | 61.3 KB | 203 µs |
| quickjs | c | 4.7 MB | 4.8 MB | 12.4 MB | 2.8 KB | 108 µs |
| luau-jit | b | 21.9 MB | 22.5 MB | 22.2 MB | 19.7 KB | 205 µs |
| luau-jit | c | 16.4 MB | 16.5 MB | 16.3 MB | 13.5 KB | 183 µs |
| luau | b | 21.5 MB | 22.2 MB | 21.8 MB | 19.3 KB | 158 µs |
| luau | c | 16.4 MB | 16.5 MB | 16.3 MB | 13.5 KB | 149 µs |
| v8 | b | 249.7 MB | 426.1 MB | 426.9 MB | 428.3 KB | 291 µs |
| v8 | c | 40.8 MB | 55.2 MB | 54.5 MB | 48.5 KB | 39 µs |
| v8-jitless | b | 241.3 MB | 241.3 MB | 240.4 MB | 239.0 KB | 290 µs |
| v8-jitless | c | 28.5 MB | 28.6 MB | 28.4 MB | 21.2 KB | 39 µs |

## Memory, 5000 users, script `glue` (4 worker threads)

| engine | isolation | RSS after first run | RSS after 20 more | peak RSS | per user | create per user |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 4.1 MB | 4.2 MB | 12.4 MB | 491 B | 68 µs |
| quickjs | b | 292.2 MB | 292.3 MB | 291.8 MB | 59.4 KB | 247 µs |
| quickjs | c | 5.9 MB | 6.0 MB | 12.4 MB | 829 B | 103 µs |
| luau-jit | b | 61.7 MB | 64.6 MB | 64.4 MB | 12.5 KB | 205 µs |
| luau-jit | c | 17.5 MB | 17.6 MB | 17.2 MB | 2.9 KB | 148 µs |
| luau | b | 43.7 MB | 46.2 MB | 45.7 MB | 8.8 KB | 159 µs |
| luau | c | 17.5 MB | 17.6 MB | 17.2 MB | 2.9 KB | 156 µs |
| v8 | b | 1.18 GB | 2.04 GB | 2.05 GB | 427.2 KB | 309 µs |
| v8 | c | 48.1 MB | 56.4 MB | 56.1 MB | 9.9 KB | 30 µs |
| v8-jitless | b | 1.17 GB | 1.19 GB | 1.19 GB | 247.2 KB | 318 µs |
| v8-jitless | c | 29.4 MB | 29.9 MB | 29.5 MB | 4.5 KB | 32 µs |

## Throughput, script `iban`

| engine | isolation | runs/s, 1 thread | time per run | p50 | p99 | runs/s, 8 threads | CPU per run, 8 threads |
|---|---:|---:|---:|---:|---:|---:|---:|
| rust | c | 3007405 | 0.33 µs | 0.33 µs | 0.42 µs | 22748946 | 0.35 µs |
| quickjs | b | 234604 | 4.26 µs | 4.54 µs | 6.71 µs | 1943904 | 4.11 µs |
| quickjs | c | 318933 | 3.14 µs | 3.08 µs | 4.12 µs | 2351677 | 3.40 µs |
| luau-jit | b | 435660 | 2.30 µs | 2.25 µs | 8.96 µs | 3855458 | 2.08 µs |
| luau-jit | c | 615725 | 1.62 µs | 1.46 µs | 4.67 µs | 4650967 | 1.72 µs |
| luau | b | 483090 | 2.07 µs | 1.92 µs | 5.21 µs | 3795376 | 2.11 µs |
| luau | c | 546348 | 1.83 µs | 1.67 µs | 4.88 µs | 4082092 | 1.96 µs |
| v8 | b | 848917 | 1.18 µs | 1.29 µs | 2.79 µs | 9491487 | 0.84 µs |
| v8 | c | 1920690 | 0.52 µs | 0.50 µs | 0.71 µs | 14033256 | 0.57 µs |
| v8-jitless | b | 443869 | 2.25 µs | 2.00 µs | 2.92 µs | 4295786 | 1.86 µs |
| v8-jitless | c | 622698 | 1.61 µs | 1.54 µs | 2.29 µs | 4611209 | 1.74 µs |

## Throughput, script `iban-bigint`

| engine | isolation | runs/s, 1 thread | time per run | p50 | p99 | runs/s, 8 threads | CPU per run, 8 threads |
|---|---:|---:|---:|---:|---:|---:|---:|
| quickjs | b | 280051 | 3.57 µs | 3.50 µs | 6.00 µs | 2455639 | 3.25 µs |
| quickjs | c | 386145 | 2.59 µs | 2.46 µs | 3.33 µs | 2918454 | 2.74 µs |
| v8 | b | 993501 | 1.01 µs | 1.00 µs | 1.58 µs | 11184113 | 0.72 µs |
| v8 | c | 2024219 | 0.49 µs | 0.50 µs | 0.62 µs | 13614671 | 0.59 µs |
| v8-jitless | b | 606087 | 1.65 µs | 1.46 µs | 2.08 µs | 6143477 | 1.30 µs |
| v8-jitless | c | 946914 | 1.06 µs | 1.04 µs | 1.54 µs | 6945422 | 1.16 µs |

## Throughput, script `glue`

| engine | isolation | runs/s, 1 thread | time per run | p50 | p99 | runs/s, 8 threads | CPU per run, 8 threads |
|---|---:|---:|---:|---:|---:|---:|---:|
| rust | c | 15044 | 66 µs | 66 µs | 107 µs | 111446 | 72 µs |
| quickjs | b | 8896 | 112 µs | 116 µs | 169 µs | 62168 | 129 µs |
| quickjs | c | 9808 | 102 µs | 98 µs | 131 µs | 70457 | 114 µs |
| luau-jit | b | 5977 | 167 µs | 162 µs | 238 µs | 49898 | 160 µs |
| luau-jit | c | 7259 | 138 µs | 134 µs | 170 µs | 50418 | 159 µs |
| luau | b | 7064 | 142 µs | 136 µs | 206 µs | 51486 | 155 µs |
| luau | c | 6019 | 166 µs | 162 µs | 198 µs | 51917 | 154 µs |
| v8 | b | 35921 | 28 µs | 27 µs | 35 µs | 280043 | 29 µs |
| v8 | c | 40264 | 25 µs | 24 µs | 35 µs | 288613 | 28 µs |
| v8-jitless | b | 31723 | 32 µs | 31 µs | 41 µs | 244529 | 33 µs |
| v8-jitless | c | 35487 | 28 µs | 28 µs | 49 µs | 236054 | 34 µs |

## Fixed load: 1000 users, each runs `iban` once per second

| engine | isolation | runs/s | CPU per run | CPU (of one core) | RSS | late ticks |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 1000 | 9.38 µs | 0.9% | 2.4 MB | 0 |
| quickjs | b | 1000 | 40 µs | 4.0% | 65.2 MB | 0 |
| quickjs | c | 1000 | 24 µs | 2.4% | 4.0 MB | 0 |
| luau-jit | b | 1000 | 38 µs | 3.8% | 37.7 MB | 0 |
| luau-jit | c | 1000 | 29 µs | 2.9% | 15.4 MB | 0 |
| luau | b | 1000 | 36 µs | 3.6% | 28.0 MB | 0 |
| luau | c | 1000 | 27 µs | 2.7% | 15.2 MB | 0 |
| v8 | b | 1000 | 56 µs | 5.6% | 220.2 MB | 0 |
| v8 | c | 1000 | 22 µs | 2.2% | 47.9 MB | 0 |
| v8-jitless | b | 1000 | 37 µs | 3.7% | 212.9 MB | 0 |
| v8-jitless | c | 1000 | 23 µs | 2.3% | 26.4 MB | 2 |

## Fixed load: 5000 users, each runs `iban` once per second

| engine | isolation | runs/s | CPU per run | CPU (of one core) | RSS | late ticks |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 5000 | 3.48 µs | 1.7% | 3.4 MB | 0 |
| quickjs | b | 5000 | 31 µs | 15.3% | 310.7 MB | 113 |
| quickjs | c | 5001 | 13 µs | 6.6% | 5.3 MB | 0 |
| luau-jit | b | 5000 | 22 µs | 10.9% | 146.1 MB | 0 |
| luau-jit | c | 5000 | 11 µs | 5.6% | 16.5 MB | 0 |
| luau | b | 4999 | 20 µs | 9.8% | 88.7 MB | 0 |
| luau | c | 4999 | 12 µs | 5.8% | 16.3 MB | 0 |
| v8 | b | 5001 | 29 µs | 14.3% | 1.14 GB | 0 |
| v8 | c | 4999 | 6.01 µs | 3.0% | 53.0 MB | 0 |
| v8-jitless | b | 5001 | 26 µs | 13.1% | 1.13 GB | 0 |
| v8-jitless | c | 4999 | 12 µs | 5.9% | 30.1 MB | 42 |

## Fixed load: 1000 users, each runs `glue` once per second

| engine | isolation | runs/s | CPU per run | CPU (of one core) | RSS | late ticks |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 1000 | 201 µs | 20.1% | 3.0 MB | 0 |
| quickjs | b | 1000 | 367 µs | 36.7% | 61.9 MB | 0 |
| quickjs | c | 1000 | 290 µs | 29.0% | 4.7 MB | 0 |
| luau-jit | b | 1000 | 444 µs | 44.4% | 22.6 MB | 6 |
| luau-jit | c | 1000 | 424 µs | 42.4% | 16.3 MB | 0 |
| luau | b | 1000 | 429 µs | 42.9% | 22.2 MB | 0 |
| luau | c | 1000 | 414 µs | 41.4% | 16.4 MB | 0 |
| v8 | b | 1000 | 200 µs | 20.0% | 287.3 MB | 0 |
| v8 | c | 1000 | 143 µs | 14.3% | 54.8 MB | 0 |
| v8-jitless | b | 1000 | 172 µs | 17.2% | 240.5 MB | 0 |
| v8-jitless | c | 1000 | 151 µs | 15.1% | 28.0 MB | 11 |

## Fixed load: 5000 users, each runs `glue` once per second

| engine | isolation | runs/s | CPU per run | CPU (of one core) | RSS | late ticks |
|---|---:|---:|---:|---:|---:|---:|
| rust | c | 5000 | 111 µs | 55.5% | 4.2 MB | 0 |
| quickjs | b | 5000 | 134 µs | 67.0% | 292.3 MB | 0 |
| quickjs | c | 4999 | 132 µs | 65.8% | 6.0 MB | 0 |
| luau-jit | b | 5000 | 171 µs | 85.7% | 66.5 MB | 0 |
| luau-jit | c | 5000 | 164 µs | 81.8% | 17.7 MB | 77 |
| luau | b | 5000 | 157 µs | 78.6% | 47.7 MB | 0 |
| luau | c | 5000 | 159 µs | 79.7% | 17.6 MB | 0 |
| v8 | b | 5000 | 101 µs | 50.4% | 1.25 GB | 0 |
| v8 | c | 5000 | 85 µs | 42.7% | 56.5 MB | 0 |
| v8-jitless | b | 5000 | 85 µs | 42.4% | 1.19 GB | 0 |
| v8-jitless | c | 5000 | 74 µs | 37.1% | 30.0 MB | 3 |

