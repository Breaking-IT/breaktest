| Median of 3 measured runs | BreakTest Rust | k6 | Gatling | Locust | BreakTest JMeter fork |
| --- | ---: | ---: | ---: | ---: | ---: |
| Full-run requests/s | 3,946 | 3,947 | 3,948 | 3,511 | 3,866 |
| Steady requests/s | 4,009 | 4,001 | 4,000 | 3,821 | 4,002 |
| Average CPU during load | 28.2% | 80.1% | 64.9% | 66.5% | 122.3% |
| Steady CPU (52 s window) | 24.4% | 65.8% | 55.9% | 63.8% | 70.5% |
| Peak CPU | 46.7% | 204.1% | 261.9% | 87.5% | 582.1% |
| CPU µs/request, full run | 74 | 206 | 181 | 197 | 325 |
| CPU µs/request, steady | 61 | 165 | 140 | 169 | 175 |
| Average memory, MiB | 405 | 5,075 | 1,071 | 2,204 | 4,859 |
| Peak memory, MiB | 483 | 6,537 | 1,128 | 3,541 | 5,813 |

BreakTest uses the latest three optimized runs; other engines retain their earlier three runs on the same workload.
