# CPU profile: scripted 2,500-user HTTPS workload

Profiled 15 November 2026 on the same Apple M4 Pro. Production engine code and the
original optimized binary were unchanged. The benchmark sampler now ignores a
macOS exiting-process sample whose CPU counter resets to zero (details below).

## Conclusion

Response decoding is the main target, not custom JavaScript. The original 60.2%
BreakTest versus 57.0% Gatling steady CPU difference is only 3.2 percentage points
of one core (about 5.6% relative). It is not proof of a durable Gatling advantage:
this session's full-workload controls measured 51.2–52.8%. Compare the diagnostic
variants within this session, not their absolute CPU with yesterday's/earlier numbers.

## CPU samples

Apple Instruments Time Profiler attached 12 seconds after launch, recording for
15 seconds. The run was extended to 40 seconds to keep the entire capture under
steady load. 7,338 running samples, with sleeping states excluded. This instrumented
run is used for attribution, not benchmark CPU/latency numbers. Its 94,894 requests
all succeeded, matched server counts, and used 2,500 client connections.

| Stack category | Share of running samples |
|---|---:|
| gzip decoding | 61.4% |
| other HTTP/runtime/system | 14.8% |
| UTF-8 validation | 9.7% |
| TLS/crypto | 8.3% |
| scripting/V8 | 2.8% |
| regex | 1.8% |
| assertions | 1.2% |

These are non-overlapping, symbol-based stack categories; inlining and unwinding
limit precision. TLS includes its socket calls. Runtime/system includes scheduling,
timing and other unclassified work. They are approximate CPU attribution, not
wall-clock latency shares. The [analysis script](analyze_profile.py) records the
classification rules and [raw symbol totals](profiles/time-profiler/analysis.json).

Key frames: `http::decode` 61.4% inclusive; `miniz_oxide::decompress_fast` 36.7%
self; `miniz_oxide::transfer` 16.6% self; `String::from_utf8_lossy` 9.7% inclusive;
`script::Engine::run` 2.7% inclusive. The script watchdog contributes about 0.04%.

## Workload controls (no profiler attached)

Two thirty-second runs per variant, rotating their order; same 2,500 VUs, five-second
ramp, pacing, body content and release binary. All eight passed exact request-count,
connection-count and zero-error checks.

| Variant | Median steady CPU | Whole-process CPU µs/request | Requests/s |
|---|---:|---:|---:|
| full | 52.0% | 217.2 | 2330.7 |
| no-script | 50.5% | 211.3 | 2330.7 |
| no-regex | 51.6% | 214.5 | 2330.6 |
| stored-gzip | 29.3% | 128.3 | 2330.8 |

`no-script` omits the complete custom-code step but retains response processing.
`no-regex` removes extraction and its variable assertion, retaining status/body
assertions and scripting. Their small differences do not justify detailed savings
claims from two repeats. `stored-gzip` retains gzip decoding and identical decoded
content but avoids DEFLATE compression; wire bytes rise from 28,057 to 65,564.
Its large improvement, despite more TLS/network bytes, supports the decoder finding;
it is not a perfect isolation of decode cost and is not a proposed production change.

## Isolated optimization probes

The [probe](decode-probe/src/main.rs) uses this exact response and flate2 1.1.11,
miniz_oxide 0.9.1 / zlib-rs 0.6.8, optimized with thin LTO. Three rounds per case,
10,000 decodes per round; each output is checked for equality. UTF-8 cases use
100,000 calls per round. These are warm microbenchmarks, not measured end-to-end
engine improvements. Decode times include output verification.

| Decoder / output capacity | Median µs/body |
|---|---:|
| miniz, 0 bytes | 101.02 |
| miniz, 65536 bytes | 99.75 |
| miniz, 131072 bytes | 100.02 |
| zlib-rs, 0 bytes | 97.77 |
| zlib-rs, 65536 bytes | 91.92 |
| zlib-rs, 131072 bytes | 92.62 |

| UTF-8 path (miniz probe rounds) | Median µs/body |
|---|---:|
| String::from_utf8_lossy | 15.62 |
| std::str::from_utf8 (checked) | 1.11 |
| simdutf8::basic::from_utf8 (checked) | 0.36 |

## Optimization priority

1. **Valid UTF-8 fast path, existing lossy fallback.** At
   [`exec/mod.rs:216`](../../crates/bt-engine/src/exec/mod.rs#L216), first try
   `std::str::from_utf8`; return borrowed text on success, otherwise call the existing
   `String::from_utf8_lossy`. This needs no dependency and preserves replacement
   behavior for malformed UTF-8. The probe saves about 14.5 µs/body, corresponding
   to roughly 3.6 percentage points of a core at 2,500 requests/s. That estimate is
   comparable to the entire original gap, but must be validated end to end. Test
   ASCII, multibyte UTF-8 and malformed inputs. SIMD adds a dependency for less than
   another 1 µs/body in this fixture, so start with the standard-library path.
2. **Decoder backend and bounded buffer strategy.**
   [`http.rs:1312`](../../crates/bt-engine/src/http.rs#L1312) starts with an empty Vec
   and `MultiGzDecoder`. zlib-rs plus 64 KiB capacity improves this probe by about 9%,
   substantially less than removing DEFLATE. Preallocation alone helps only about
   1–2%; do not assume the 61% decoder share is all removable. Benchmark native zlib
   or zlib-ng and other payloads before choosing a backend. Preserve concatenated
   gzip, CRC/error behavior and the decoded-body limit. Avoid blindly trusting gzip
   size fields or allocating 64 KiB for every small response; compare bounded sizing
   or worker-local scratch buffers.
3. **Stop regex iteration when only one result is required.**
   [`exec/extract.rs:49`](../../crates/bt-engine/src/exec/extract.rs#L49) calls
   `group_of_each`, then selects the first value. For `First`/`Nth`, stop once enough
   matches exist, unless JMeter numbered-match variables are requested. Preserve
   `All` and `Random` semantics. The opportunity is real but small in this benchmark
   (about 1.8% of samples); it ranks behind decoding and UTF-8.
4. **Leave V8 and scheduling alone initially.** Script execution is about 2.8%.
   Replacing the scripting engine or altering user isolation is not supported by
   these measurements.

## Why Gatling can be slightly lower

The installed Netty 4.2.1 classes select `JdkZlibDecoder` by default, which calls
`java.util.zip.Inflater`; the JDK implements its inflate operation natively.
BreakTest demonstrably spends most sampled CPU in its Rust DEFLATE decoder and
lossy UTF-8 validation. This identifies credible differences in per-response cost.
Gatling also runs compiled Java session callbacks rather than the same JavaScript.
However, the scripting share is too small to make that the leading explanation.

This is an explanation supported by BreakTest stacks, local Netty/JDK bytecode,
and controlled BreakTest variants—not a measured attribution of Gatling's CPU.
A Gatling profile and longer paired steady runs are needed before claiming which
specific implementation accounts for its small original advantage. No engine
optimization has been applied or advertised as an end-to-end speedup here.

## Evidence and reproduction

- local Instruments trace (`profiles/time-profiler/cpu.trace`; not versioned), [exported stacks](profiles/time-profiler/stacks.xml), [validation](profiles/time-profiler/validation.json), [binary hashes](profiles/time-profiler/sha256.json).
- [Ablation aggregate](profiles/ablations/analysis.json), with generated plans, process samples and exact workload validation in each run directory.
- [Decoder/UTF-8 aggregate](profiles/decode-analysis.json); raw per-round CSVs and build logs are alongside it.
- Local Netty/JDK disassembly: `profiles/netty-*.txt`, `profiles/jdk-inflater-native.txt`.

```bash
python3 benches/users-https/profile.py --out /tmp/bt-profile
python3 benches/users-https/analyze_profile.py /tmp/bt-profile/stacks.xml
# Export stacks first with xctrace export --xpath selecting schema="time-profile".
python3 benches/users-https/ablate.py --out /tmp/bt-ablations
cargo run --release --manifest-path benches/users-https/decode-probe/Cargo.toml -- PAYLOAD.gz
cargo run --release --manifest-path benches/users-https/decode-probe/Cargo.toml --no-default-features --features zlib-rs -- PAYLOAD.gz
```

The ablations began with the original sampler. One first-round full run captured
an exiting process with zero RSS/CPU and therefore has an invalid raw load-average
field. The steady CPU and wait4 CPU/request reported here are unaffected. The
sampler now rejects that counter reset. All nine original comparison sample files
were audited and contain no such reset. Raw evidence was preserved rather than
silently rewriting its summary. Python syntax checks and `git diff --check` pass.

Follow-up: [implemented UTF-8 fast path and measured before/after results](UTF8-RESULTS.md).

Follow-up: [zlib-rs compatibility and A/B results](ZLIB-RESULTS.md); [fresh three-tool comparison](RESULTS.md).

Follow-up: [regex early stopping, refreshed profiles, worker and native-decoder experiments](REGEX-PROFILE.md).

Follow-up: [native zlib implemented and measured through MultiGzDecoder](NATIVE-ZLIB-RESULTS.md); [refreshed k6/Gatling table](RESULTS.md).
