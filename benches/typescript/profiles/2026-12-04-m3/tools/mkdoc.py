import json
o=json.load(open('render.json'))
doc=f'''# M3: CPU profile of the TypeScript runtime, mixed HTTP/2 and cheap HTTP/1.1 (2026-12-04)

Card M3 of `reports/cpu-memory-optimization-plan.md`. Host: Apple M4 Pro, macOS 27.0.1, the Mac that is used for development.
Nothing was committed. Profiled runs are not timing evidence, and the shares below are shares of running samples, not
measured savings.

## Binary and workloads

- Binary: `bt-bench-cand/target-prof/release/bt`, built from `d5c7bdd6` (`origin/codex/h2-tls-read-ahead`, contains PR 80 and PR 82)
  with symbols kept: `BREAKTEST_CARGO_BUDGET=off CARGO_PROFILE_RELEASE_STRIP=false CARGO_TARGET_DIR=target-prof cargo build --release --locked -p bt-cli`
  (2 min 43 s, 1.6 GB). Nothing else changed. sha256 starts `9f2ed7c17144`. `nm` shows 139,344 symbols, among them 3,926 with `bt_engine` and
  about 70,000 with `v8`. The harness records `004ea02f` as `currentRevision`; that is the benchmarks branch, not the binary (see HARNESS.md).
- Fixtures: `bt-bench-cand/target/release/examples/mock_https` (HTTP/2) and `bench_target` (HTTP/1.1), as in M1 and M2.
- Mixed HTTP/2: `run.py --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 1 --cooldown 3`, no `--baseline`. Result folder
  `results/2026-12-04-m3-mixed`.
- Cheap HTTP/1.1: `cheap.py --pairs 1 --cases native --startup-runs 0`, default size (1,000 users, 2 workers, 30 s). Result folder
  `results/2026-12-04-m3-cheap`.
- Both harness runs exited 0, so the harness audits passed (zero errors; for mixed: HTTP/2 only, client and server request counts equal,
  4,000 audited users; for cheap: exact server counts). Mixed: 453,648 requests. Cheap: 300,000 requests. The warmup run came first and
  was not profiled.

## Capture

Instruments Time Profiler through `xctrace record --template "Time Profiler" --attach <pid> --time-limit <N>s --no-prompt`
(`tools/watch_attach.py`). A helper polled `ps` every 0.1 s for the measured run's client (the command line contains
`pair-1-current/breaktest.config.ts` or `native-1-current/breaktest.config.ts`, so the warmup client is skipped) and started `xctrace` at the
requested offset from the client's start.

| | Mixed | Cheap native |
|---|---|---|
| attach after client start | 55.0 s | 5.0 s |
| time limit | 52 s | 20 s |
| first to last running sample | 52.5 s | 20.4 s |
| **running samples** (1 ms weight each) | **{o['mixed_samples']}** | **{o['cheap_samples']}** |
| sample count against whole-run CPU of the harness | 0.31 cores sampled; 84 µs x about 3,950 req/s = 0.33 | 0.245 cores sampled; 25 µs x about 9,200 req/s = 0.23 |
| samples on P / E cores | 52% / 48% | 50% / 50% |

The agreement of the sample count with the harness CPU time says the table holds running time only (blocked threads are not recorded).
It is a plausibility check, not a measurement. `xctrace` did not need extra permissions. `sample` was not used.
The whole `.trace` bundles stay in the scratchpad (they contain the environment of the process); exports of the `time-profile` table were
analysed with `tools/load.py` and `tools/analyze.py`.

## How samples were attributed

- A sample is a stack of frames, leaf first. Rust v0 names were demangled with Xcode's `llvm-cxxfilt` (generic arguments removed). Because
  that drops the module of inherent impls (`exec::jsflow::User` shows as `exec::User`), the module path from a second, simple demangler is
  matched as well.
- **Inclusive attribution by the nearest matching frame**: walking from the leaf towards the root, the first frame that matches a category
  decides it. So `memmove` called from rustls counts as memmove, not TLS, and `malloc` called from V8 counts as allocation. This is why the
  allocation and copy categories cut across the others; their calling contexts are listed separately.
- V8 frames are weak: if the leaf is in V8 and a V8 garbage-collection frame is on the stack, the sample is V8 GC; otherwise, the nearest V8
  frame decides between JavaScript execution (JIT code at unsymbolicated addresses, interpreter and builtins) and V8 other. A V8 leaf called
  from Rust code stays V8, so the bridge category is Rust code only, not time spent in V8 on the bridge's behalf.
- `zstd`, `crc32` and `sha2` frames count as metrics and results when a writer, local DB or metrics frame is on the stack, otherwise zstd and crc32 count as
  content decoding. Frames of `bt_engine` that match nothing else are "other"; tokio frames are matched after those, so scaffolding at the
  root of every stack (`LocalSet::tick`) does not absorb the unattributed samples.
- JIT code has no symbols. Unsymbolicated addresses in a system library are grouped per library in the leaf table. The category rules are
  in `tools/analyze.py`; they are a judgement, and the shares move by a few tenths of a percent if a rule is changed.

## Mixed HTTP/2 (4,000 users, 4 workers, plateau)

### Threads

{o['mixed_threads']}

The four load workers carry 97.7%, each about 24.5%. V8 helper threads: 56 samples compiling (TurboFan/Maglev), 37 in garbage-collection frames,
3 other. V8 garbage collection on all threads is 0.6% (0.4% on workers, 0.2% on helpers).

### Categories

{o['mixed_cats']}

Socket and event-loop syscalls by call:

{o['mixed_sys']}

Rust side of the script bridge, by function (nearest matching frame; closures of `js_flow_inner` are the async driver of the user flow):

{o['mixed_bridge']}

Inclusive share of samples with the function anywhere on the stack (includes the V8 time below it; `flow_enter` and `send_callback` do not exist
under those names in this build and never appear): {o['mixed_incl']}.

Request preparation and HTTP client outside the transport, top functions:

{o['mixed_http']}

### 40 largest leaf symbols

{o['mixed_leaf']}

The gzip leaf is one unsymbolicated address range in Apple's `libz.1.dylib` (`inflate`, 1.04% more, is symbolicated); all of it sits under
`bt_engine::http::content_encoding::decode`. The category shown for a symbol is the one most of its samples fell in.

### Allocation and memmove contexts

Allocation. {o['mixed_alloc']}

memmove (memmove and memcpy only; `memset` 0.6% and `bzero` 0.1% are in the category but not here). {o['mixed_copy']}

Other leaf facts: clock reads (`mach_absolute_time`, `clock_gettime`) are 1.9% of samples, mostly called from `http::Client::once` (0.41%),
the tokio timer driver's park (0.34%), `request_with_hook` (0.24%) and `run_controlled` (0.24%). SipHash is 0.71% (`hash_one` 0.41%).
`_platform_memcmp` is 0.79%, mostly under `hashbrown` and `indexmap` entry lookups and `site_shape`.
Under `recvfrom` the caller is always the tokio TCP read (8.2%), under `writev` the tokio vectored write (4.4%) and under `kevent` the
tokio I/O driver `turn` (4.7%).

## Cheap HTTP/1.1 `native` (1,000 users, 2 workers)

### Threads

{o['cheap_threads']}

### Categories

{o['cheap_cats']}

TLS, gzip and h2 are 0% because the workload is plain HTTP/1.1 with 256-byte uncompressed responses.

Socket and event-loop syscalls by call:

{o['cheap_sys']}

`recvfrom` by caller: `LeanConn::exchange` 14.0% (the read of the response), `LeanConn::is_alive` 5.5% (the check before a pooled connection is reused,
the call that card H1 describes). `sendto` is entirely `TcpStream::try_write`.

Rust side of the script bridge, by function:

{o['cheap_bridge']}

Inclusive share of samples with the function anywhere on the stack: {o['cheap_incl']}.

Request preparation and HTTP client outside the transport, top functions:

{o['cheap_http']}

### 40 largest leaf symbols

{o['cheap_leaf']}

### Allocation and memmove contexts

Allocation. {o['cheap_alloc']}

memmove (memmove and memcpy only; `memset` 1.1% and `bzero` 0.1% are in the category but not here). {o['cheap_copy']}

Other leaf facts: clock reads are 6.3% of samples (`mach_absolute_time` alone 4.9%), called from `http::Client::send` (1.76%), the `run_controlled`
closures (1.46%), `request_with_hook` (0.84%) and `http::Client::once` (0.66%). SipHash is 1.7% (`hash_one` 1.26%) and `_platform_memcmp` 1.1%, of which
0.78% under `hashbrown` `rustc_entry`. URL and IDNA parsing (`url::`, `idna::`) are on 3.8% of stacks (2.1% in the mixed run).

## Findings that bear on the plan's cards

All shares are of running samples in the profile; none is a predicted saving.

**Both workloads.**
- The script runtime (V8 execution 4.6%, V8 other 6.1%, V8 GC 0.6%, Rust bridge 4.1%) is 15.4% of the mixed profile and (1.8 + 5.7 + 0.3 + 5.0) 12.8% of
  the cheap one. That fits the plan's 10 to 20% estimate (section 3.3). Syscalls, TLS, gzip, memmove and allocation together are 61% of the
  mixed profile and 57% of the cheap one.
- `memmove` is 10 to 11% in both and no card removes copies, except T4 (low expectation). The contexts are spread: mixed, `h2` connection poll
  1.9%, rustls plaintext copy 1.2%, the deframer 1.0%, `http::read_ahead` 1.15%, `send_http` 1.1%, `pending_operation` 0.8%; cheap, `send_http` 3.4%,
  `pending_operation` 2.2%, `js_flow_inner` 1.5%.
- Allocation (libsystem malloc, Apple's xzone allocator) is 6.8% and 6.7%, shared across TLS, h2, http, bridge and metrics. This supports B1 as a
  measurement to run; it says nothing about mimalloc itself.
- Clock reads (`mach_absolute_time`, `clock_gettime`) are 1.9% (mixed) and 6.3% (cheap) of samples, called from the HTTP client, the request hook and the
  tokio timer driver. No card names them; H6 (per-request timer) is the closest.
- URL and IDNA parsing on every request (`url::parser`, `idna::uts46`) is on 2.1% (mixed) and 3.8% (cheap) of stacks. No card names it
  (H4 is about the origin and its hashing, not about parsing the URL).

**Mixed HTTP/2.**
- gzip decoding is the largest category, 14.5% (libz 14.2%), all under `content_encoding::decode`. T3 (validate the gzip backend on Linux and
  Windows) is the only card on it. S1 and S2 do not apply here, as the plan already says.
- TLS and crypto is 11.4%, of which the AES-GCM decrypt kernel alone is 9.2%. T1 (offer AES-128-GCM first) is about this kernel. Which suite the
  fixture negotiated was not checked here, so whether T1 changes this profile is not known.
- Socket syscalls are 17.4% (`recvfrom` 8.2%, `kevent` 4.7%, `writev` 4.4%). `recv` is now 1.27 calls per request (M2); it is still the largest syscall because of
  the bytes it copies.
- The `h2` crate and `bt_engine::http::h2_client` are 8.5%: connection poll 1.2%, drop glue 1.2%, `HeaderBlock::into_encoding` 0.5%, the stream store
  (a SipHash `HashMap`, slab insert). No card covers h2 internals (`vendor/h2` is patched, ground rule 8).
- V8 garbage collection is 0.6% on all threads together; the helper threads as a whole are 0.6%. For CPU this makes the GC-flag part of S4 pointless on this
  workload; S4's memory side is not judged by a CPU profile (X1).
- The bridge functions the plan lists are small: `flow_resume` is 0.2% as the nearest frame (10.8% inclusive of the V8 time below it), `flow_state` 0.1%,
  `response_object` and `store_vars` under 0.1%; `Watch::start` and `Watch::end` (the watchdog) are 0.05% each inclusive. S5's lock part
  and S6 to S8 have nothing large to remove here. `site_shape` (0.3%, 2.7% inclusive), `pooled` and `rebind` are the larger bridge items and belong to the
  call-site code (S12, if `mixed.ts` has dynamic call sites; not checked).
- Metrics and results are 2.5% (SipHash, `hashbrown` and `indexmap` entry lookups, the recorder), supporting R1 and R4 only weakly. The writer thread is
  1.0% and the local DB threads 0.4% (R6 low priority, R5 not visible). Checks and extraction are 1.3% (R7 pointless here).
- tokio runtime and timers are 3.0% (timer-driver park 0.5%, `process_at_time` 0.2%): H6 is small on this workload.
- No handshakes happen after the ramp (H9, T5 do not apply to this profile).

**Cheap HTTP/1.1.**
- Syscalls are 40.1%: `recvfrom` 19.6% and `sendto` 18.8%. `LeanConn::is_alive` accounts for 5.5% of all samples through its `recvfrom`, which supports H1.
  Neither call is split by outcome, so the profile cannot tell how much of that is the failing read.
- Request preparation and the HTTP client outside the transport are 12.0%, with `Client::headers` allocating on 1.0%. This supports H2 to H5 as a group (H3 for
  `Client::headers`), larger here than in the mixed run (6.2%).
- Metrics and results are 5.1%: SipHash `Hasher::write` 1.3%, `hashbrown` `rustc_entry` 1.0%, `hash_one` 0.4%, memcmp under `rustc_entry` 0.8%. This supports R1 (key
  lookup without allocation and hashing); R2 and R3 are not visible.
- tokio runtime and timers are 6.5%: `poll_notified` 1.2%, `process_at_time` 1.1%, `Sleep::poll` 0.3%. This supports H6, and the `Notify` wakeup path shows at 1.2% (no card names it).
- V8 GC 0.3%, checks 0.2%: S4 (GC part), R7 pointless here.

**Not covered by any card:** copies (above), clock reads, URL parsing per request, the `h2` crate's internals, `kevent` at 4.7% in the mixed run (M2 found
1.68 `kevent` calls per request after PR 82), and the bridge's driver code (closures of `js_flow_inner`, about 2% in both).

## Limits of the evidence

- One profiled run per workload. Time Profiler samples running threads at 1 ms; 16,090 and 4,989 samples give a resolution of about 0.1 to 0.3 percentage points
  for shares near 1%. Differences of a few tenths between rows are noise.
- The category rules are a judgement (nearest-frame attribution, see above). `memmove` and allocation take their samples out of the category that called
  them; the owner lines show where they came from, but the owner is attributed by the same rules.
- `kevent` while idle cannot be told from working `kevent`; `xctrace` records running samples only, so idle waits in blocked threads are not included, but a thread
  spinning in `kevent(timeout)` that the kernel reports as running would be.
- JIT code is unsymbolicated and counted as JavaScript execution only when it is the nearest V8 frame; time in unsymbolicated libz is grouped by library.
  The Rust v0 demangling is `llvm-cxxfilt` plus a heuristic for module paths; closure names stay anonymous (`{{closure}}`), so some rows (the `js_flow_inner` closures) cannot be
  assigned to a source function without line numbers.
- The binary is not the stripped release binary but the same code with symbols; the code should be identical, but the checksum differs and instruction layout may differ slightly.
- Profiling slows the process; the harness reported 84 µs per request (mixed) and 25 µs (cheap) during these runs. These are not measurements.
- Background on the host: the owner's Studio dev session (`target/debug/bt-studio`), a `bt check-server`, and, at the start, the `page-stats` worktree's debug `bt-studio`, `bt check-server`
  and `bt validate`; all debug builds, not stopped. No benchmark process was running at either preflight and the three ports were free. The build finished before the first
  measured run; no builds ran during a capture.
- Only the candidate `d5c7bdd6` was profiled; the profile says nothing about `main`.

## Reproduce

`W` is the worktrees folder. Run from `bt-benchmarks`. Scripts are copied to `profiles/2026-12-04-m3/tools/` (paths inside are the scratchpad paths used here).

    cd $W/bt-bench-cand && BREAKTEST_CARGO_BUDGET=off CARGO_PROFILE_RELEASE_STRIP=false CARGO_TARGET_DIR=target-prof cargo build --release --locked -p bt-cli
    nm target-prof/release/bt | grep -c bt_engine        # symbols present
    tools/preflight.sh                                    # no benchmark process, ports 18443 18080 18444 free
    # mixed: the helper waits for pair-1-current, then runs xctrace for 52 s starting 55 s after the client started
    python3 tools/watch_attach.py --match pair-1-current/breaktest.config.ts --delay 55 --duration 52 --out OUT/mixed/cpu.trace &
    python3 benches/typescript/run.py --out results/2026-12-04-m3-mixed --binary $W/bt-bench-cand/target-prof/release/bt \\
      --server $W/bt-bench-cand/target/release/examples/mock_https --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 1 --cooldown 3
    # cheap native
    python3 tools/watch_attach.py --match native-1-current/breaktest.config.ts --delay 5 --duration 20 --out OUT/cheap/cpu.trace &
    python3 benches/typescript/cheap.py --out results/2026-12-04-m3-cheap --binary $W/bt-bench-cand/target-prof/release/bt \\
      --server $W/bt-bench-cand/target/release/examples/bench_target --pairs 1 --cases native --startup-runs 0
    # export and analyse
    xctrace export --input OUT/mixed/cpu.trace --xpath '/trace-toc/run[@number="1"]/data/table[@schema="time-profile"]' --output OUT/mixed/tp.xml
    python3 -I tools/analyze.py mixed OUT/mixed/tp.xml profiles/2026-12-04-m3   # same for cheap
    python3 -I tools/extra.py mixed OUT/mixed/tp.xml                            # clock, SipHash, memcmp, libz callers

`tools/load.py` needs Xcode's `llvm-cxxfilt` (path inside the file). Raw outputs in `profiles/2026-12-04-m3/`: `{{mixed,cheap}}-analysis.json` (all tables, per-thread and
per-category-by-thread rows, 25 detail rows per category), `-analysis.txt`, `-extra.json`, `-capture-info.json`.
'''
open('/Users/jvangaalen/git/breakingit/breaktest-rs/.claude/worktrees/bt-benchmarks/benches/typescript/M3-PROFILE.md','w').write(doc)
print(len(doc))
