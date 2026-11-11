| Measurement | Value | Unit | Notes |
|---|---:|---|---|
| `startup.http.plain.first_byte_ms` | 0.86 | ms | launch of main to first byte sent |
| `startup.http.plain.process_ms` | 3.23 | ms | whole process, one request |
| `startup.http.script.first_byte_ms` | 4.68 | ms | launch of main to first byte sent |
| `startup.http.script.process_ms` | 6.50 | ms | whole process, one request |
| `startup.https.plain.first_byte_ms` | 0.51 | ms | launch of main to first byte sent |
| `startup.https.plain.process_ms` | 2.02 | ms | whole process, one request |
| `startup.https.script.first_byte_ms` | 4.01 | ms | launch of main to first byte sent |
| `startup.https.script.process_ms` | 5.94 | ms | whole process, one request |
| `startup.h2.plain.first_byte_ms` | 0.44 | ms | launch of main to first byte sent |
| `startup.h2.plain.process_ms` | 2.12 | ms | whole process, one request |
| `startup.h2.script.first_byte_ms` | 4.32 | ms | launch of main to first byte sent |
| `startup.h2.script.process_ms` | 6.48 | ms | whole process, one request |
| `startup.h3.plain.first_byte_ms` | 0.58 | ms | launch of main to first byte sent |
| `startup.h3.plain.process_ms` | 2.43 | ms | whole process, one request |
| `startup.h3.script.first_byte_ms` | 4.01 | ms | launch of main to first byte sent |
| `startup.h3.script.process_ms` | 6.14 | ms | whole process, one request |
| `cpu.http.1000.bt_us_per_request` | 61.75 | µs | 953 req/s, 0 errors, peak 20 MB |
| `cpu.http.10000.bt_us_per_request` | 24.33 | µs | 9546 req/s, 0 errors, peak 20 MB |
| `cpu.http.50000.bt_us_per_request` | 11.66 | µs | 47784 req/s, 0 errors, peak 42 MB |
| `cpu.https.1000.bt_us_per_request` | 61.36 | µs | 949 req/s, 0 errors, peak 20 MB |
| `cpu.https.10000.bt_us_per_request` | 27.58 | µs | 9521 req/s, 0 errors, peak 26 MB |
| `cpu.https.50000.bt_us_per_request` | 13.63 | µs | 47711 req/s, 0 errors, peak 73 MB |
| `cpu.h2.1000.bt_us_per_request` | 81.55 | µs | 953 req/s, 0 errors, peak 20 MB |
| `cpu.h2.10000.bt_us_per_request` | 35.93 | µs | 9485 req/s, 0 errors, peak 91 MB, target counted 190382 |
| `cpu.h2.50000.bt_us_per_request` | 21.70 | µs | 47641 req/s, 0 errors, peak 406 MB, target counted 955574 |
| `cpu.h3.1000.bt_us_per_request` | 118.94 | µs | 954 req/s, 0 errors, peak 21 MB |
| `cpu.h3.10000.bt_us_per_request` | 37.82 | µs | 9597 req/s, 0 errors, peak 82 MB |
| `cpu.h3.50000.bt_us_per_request` | 22.93 | µs | 48023 req/s, 0 errors, peak 357 MB, target counted 961678 |
| `memory.http.1000.peak_mb` | 20.39 | MB | 3200 requests, 0 errors |
| `memory.http.10000.peak_mb` | 30.29 | MB | 31992 requests, 0 errors |
| `memory.http.50000.peak_mb` | 299.14 | MB | 148594 requests, 0 errors |
| `memory.http.per_user_kb` | 5.83 | KB | growth from 1000 to 50000 users |
| `memory.https.1000.peak_mb` | 20.39 | MB | 3200 requests, 0 errors |
| `memory.https.10000.peak_mb` | 107.14 | MB | 31992 requests, 0 errors |
| `memory.https.50000.peak_mb` | 566.36 | MB | 159676 requests, 0 errors |
| `memory.https.per_user_kb` | 11.41 | KB | growth from 1000 to 50000 users |
| `memory.h2.1000.peak_mb` | 49.70 | MB | 3200 requests, 0 errors |
| `memory.h2.10000.peak_mb` | 405.52 | MB | 31960 requests, 0 errors |
| `memory.h2.50000.peak_mb` | 2229.42 | MB | 158759 requests, 0 errors |
| `memory.h2.per_user_kb` | 45.55 | KB | growth from 1000 to 50000 users |
| `memory.h3.1000.peak_mb` | 59.13 | MB | 3199 requests, 0 errors |
| `memory.h3.10000.peak_mb` | 459.12 | MB | 31992 requests, 0 errors |
| `memory.h3.50000.peak_mb` | 2325.99 | MB | 159758 requests, 1766 errors |
| `memory.h3.per_user_kb` | 47.37 | KB | growth from 1000 to 50000 users |
