# M3: CPU profile of the TypeScript runtime, mixed HTTP/2 and cheap HTTP/1.1 (2026-12-04)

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
| **running samples** (1 ms weight each) | **16,090** | **4,989** |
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

| Thread kind | Threads | Samples | Share |
|---|---:|---:|---:|
| load worker threads | 4 | 15,723 | 97.7% |
| results writer thread (bt-db-writer) | 1 | 168 | 1.0% |
| V8 platform/helper threads | 10 | 96 | 0.6% |
| local DB engine threads (bt-db-checkpoints + pool) | 14 | 59 | 0.4% |
| reporter thread | 1 | 37 | 0.2% |
| script watchdog | 1 | 7 | 0.0% |

The four load workers carry 97.7%, each about 24.5%. V8 helper threads: 56 samples compiling (TurboFan/Maglev), 37 in garbage-collection frames,
3 other. V8 garbage collection on all threads is 0.6% (0.4% on workers, 0.2% on helpers).

### Categories

| Category | Samples | Share |
|---|---:|---:|
| socket and event-loop syscalls | 2,793 | 17.4% |
| TLS and crypto | 1,830 | 11.4% |
| gzip and other content decoding | 2,335 | 14.5% |
| HTTP/2 framing and HPACK (h2 crate, bt_engine::http::h2_client) | 1,372 | 8.5% |
| HTTP/1.1 lean connection and transport read-ahead (bt_engine::lean, http::read_ahead) | 111 | 0.7% |
| JavaScript execution in V8 (JIT code, interpreter, builtins) | 748 | 4.6% |
| V8 garbage collection | 95 | 0.6% |
| V8 other (compile, IC, runtime, handles, microtasks) | 982 | 6.1% |
| Rust side of the script bridge | 657 | 4.1% |
| request preparation and HTTP client outside the transport | 994 | 6.2% |
| checks and extraction (regex, assert, extract, UTF-8, JSON) | 207 | 1.3% |
| metrics and results (metrics, sink, writer, local DB, hdrhistogram, zstd) | 400 | 2.5% |
| allocation (malloc, free, realloc, calloc, VM) | 1,099 | 6.8% |
| memmove/memcpy/bzero/memset | 1,780 | 11.1% |
| tokio runtime and timers | 479 | 3.0% |
| other and unattributed | 208 | 1.3% |

Socket and event-loop syscalls by call:

| Function (nearest matching frame) | Share |
|---|---:|
| `recvfrom` | 8.23% |
| `kevent` | 4.71% |
| `writev` | 4.39% |
| `write` | 0.02% |

Rust side of the script bridge, by function (nearest matching frame; closures of `js_flow_inner` are the async driver of the user flow):

| Function (nearest matching frame) | Share |
|---|---:|
| `bt_engine::exec::User::js_flow_inner::{closure}` | 0.72% |
| `unsafe extern "C" fn(_) - _ as v8::support::CFnFrom>::mapping::c_fn` | 0.50% |
| `exec::User::js_flow_inner::{closure}::{closure}` | 0.43% |
| `User::js_flow_inner::{closure}::{closure}::{closure}` | 0.40% |
| `bt_engine::exec::User::site_shape` | 0.29% |
| `bt_engine::exec::User::rebind` | 0.25% |
| `bt_engine::script::Engine::flow_resume` | 0.18% |
| `js_flow_inner::{closure}::{closure}::{closure}::{closure}` | 0.17% |
| `bt_engine::script::flow::request::request_string` | 0.13% |
| `bt_engine::script::flow::request::request_json` | 0.11% |
| `bt_engine::exec::jsflow::shape::flow_url` | 0.08% |
| `bt_engine::exec::User::pooled` | 0.07% |

Inclusive share of samples with the function anywhere on the stack (includes the V8 time below it; `flow_enter` and `send_callback` do not exist
under those names in this build and never appear): `js_flow_inner` 49.81%, `flow_resume` 10.79%, `site_shape` 2.72%, `pooled` 2.25%, `rebind` 1.55%, `record_http` 1.45%, `flow_url` 1.07%, `pending_operation` 0.94%, `request_json` 0.83%, `response_object` 0.37%, `store_vars` 0.34%, `sleep` 0.34%, `request_string` 0.24%, `flow_close` 0.21%, `flow_state` 0.18%, `finish_js_tx` 0.14%, `global_function` 0.07%, `flow_response` 0.06%, `Watch::end` 0.06%, `Watch::start` 0.05%.

Request preparation and HTTP client outside the transport, top functions:

| Function (nearest matching frame) | Share |
|---|---:|
| `http::Client::once::{closure}::{closure}` | 1.22% |
| `url::parser::Parser::after_double_slash` | 0.48% |
| `bt_engine::exec::User::request_with_hook::{closure}` | 0.40% |
| `bt_engine::http::Client::send::{closure}` | 0.36% |
| `bt_engine::exec::User::prepare` | 0.34% |
| `bt_engine::exec::User::send_http::{closure}` | 0.28% |
| `url::host::Host::parse_cow` | 0.16% |
| `idna::uts46::Uts46::process_innermost` | 0.16% |
| `http::header::name::parse_hdr` | 0.16% |
| `url::parser::Parser::parse_path` | 0.16% |

### 40 largest leaf symbols

| # | Leaf symbol | Category | Share |
|---:|---|---|---:|
| 1 | `libz.1.dylib (unsymbolicated, all addresses)` | gzip | 13.17% |
| 2 | `_platform_memmove` | copy | 10.37% |
| 3 | `ring_core_0_17_14__aes_gcm_dec_kernel` | tls | 9.21% |
| 4 | `__recvfrom` | syscalls | 8.23% |
| 5 | `kevent` | syscalls | 4.71% |
| 6 | `writev` | syscalls | 4.39% |
| 7 | `V8 JIT code (unsymbolicated addresses, all)` | js | 2.09% |
| 8 | `_xzm_xzone_malloc_tiny` | allocation | 1.46% |
| 9 | `_xzm_free_main` | allocation | 1.44% |
| 10 | `mach_absolute_time` | http | 1.32% |
| 11 | `inflate` | gzip | 1.04% |
| 12 | `core::ptr::drop_glue` | h2 | 0.99% |
| 13 | `_platform_memcmp` | metrics | 0.79% |
| 14 | `h2::proto::connection::Connection::poll` | h2 | 0.78% |
| 15 | `http::Client::once::{closure}::{closure}` | http | 0.70% |
| 16 | `<deduplicated_symbol>` | allocation | 0.67% |
| 17 | `bt_engine::exec::User::js_flow_inner::{closure}` | bridge | 0.59% |
| 18 | `_platform_memset` | copy | 0.55% |
| 19 | `h2::frame::headers::HeaderBlock::into_encoding` | h2 | 0.50% |
| 20 | `rustls::conn::ConnectionCore::process_new_packets` | tls | 0.50% |
| 21 | `_xzm_xzone_malloc_small_freelist` | allocation | 0.49% |
| 22 | `core::hash::sip::Hasher::write` | metrics | 0.48% |
| 23 | `unsafe extern "C" fn(_) - _ as v8::support::CFnFrom>::mapping::c_fn` | bridge | 0.45% |
| 24 | `&str::is_contained_in` | checks | 0.40% |
| 25 | `pthread_mutex_lock` | h2 | 0.36% |
| 26 | `xzm_malloc_zone_size` | allocation | 0.35% |
| 27 | `User::js_flow_inner::{closure}::{closure}::{closure}` | bridge | 0.32% |
| 28 | `_tlv_get_addr` | v8other | 0.31% |
| 29 | `stream::stream::next::Next::poll` | bridge | 0.31% |
| 30 | `slab::Slab::insert_at` | h2 | 0.30% |
| 31 | `pthread_mutex_unlock` | h2 | 0.30% |
| 32 | `clock_gettime` | http | 0.29% |
| 33 | `bt_engine::exec::User::prepare` | http | 0.28% |
| 34 | `_xzm_free_outlined` | allocation | 0.27% |
| 35 | `core::str::converts::from_utf8` | checks | 0.27% |
| 36 | `h2::codec::framed_read::decode_frame` | h2 | 0.26% |
| 37 | `_free` | allocation | 0.25% |
| 38 | `std::hash::random::RandomState::hash_one` | h2 | 0.23% |
| 39 | `url::parser::Parser::after_double_slash` | http | 0.23% |
| 40 | `http::header::map::HeaderMap::try_append2` | h2 | 0.22% |

The gzip leaf is one unsymbolicated address range in Apple's `libz.1.dylib` (`inflate`, 1.04% more, is symbolicated); all of it sits under
`bt_engine::http::content_encoding::decode`. The category shown for a symbol is the one most of its samples fell in.

### Allocation and memmove contexts

Allocation. Total 6.83% of samples. Five largest calling contexts (first caller outside the allocator, copy and `alloc`/`core` wrapper frames):

| Caller | Share of all samples |
|---|---:|
| `msgs::deframer::buffers::DeframerVecBuffer::read` | 0.85% |
| `bytes::bytes_mut::BytesMut::reserve_inner` | 0.52% |
| `bt_engine::exec::User::request_with_hook::{closure}` | 0.43% |
| `rustls::common_state::CommonState::take_received_plaintext` | 0.37% |
| `bt_engine::exec::User::pooled` | 0.35% |

By owning category of the stack above the allocator or copy: bridge 1.60%, tls 1.46%, http 1.31%, h2 1.08%, metrics 0.55%, allocation 0.28%, v8other 0.21%.

memmove (memmove and memcpy only; `memset` 0.6% and `bzero` 0.1% are in the category but not here). Total 10.37% of samples. Five largest calling contexts (first caller outside the allocator, copy and `alloc`/`core` wrapper frames):

| Caller | Share of all samples |
|---|---:|
| `h2::proto::connection::Connection::poll` | 1.91% |
| `rustls::common_state::CommonState::take_received_plaintext` | 1.22% |
| `bt_engine::http::read_ahead::ReadAhead::poll_read` | 1.15% |
| `bt_engine::exec::User::send_http::{closure}` | 1.08% |
| `msgs::deframer::buffers::DeframerVecBuffer::read` | 0.99% |

By owning category of the stack above the allocator or copy: h2 3.00%, tls 2.54%, http 1.65%, bridge 1.60%, lean 1.15%, gzip 0.18%, metrics 0.14%.

Other leaf facts: clock reads (`mach_absolute_time`, `clock_gettime`) are 1.9% of samples, mostly called from `http::Client::once` (0.41%),
the tokio timer driver's park (0.34%), `request_with_hook` (0.24%) and `run_controlled` (0.24%). SipHash is 0.71% (`hash_one` 0.41%).
`_platform_memcmp` is 0.79%, mostly under `hashbrown` and `indexmap` entry lookups and `site_shape`.
Under `recvfrom` the caller is always the tokio TCP read (8.2%), under `writev` the tokio vectored write (4.4%) and under `kevent` the
tokio I/O driver `turn` (4.7%).

## Cheap HTTP/1.1 `native` (1,000 users, 2 workers)

### Threads

| Thread kind | Threads | Samples | Share |
|---|---:|---:|---:|
| load worker threads | 2 | 4,860 | 97.4% |
| results writer thread (bt-db-writer) | 1 | 88 | 1.8% |
| local DB engine threads (bt-db-checkpoints + pool) | 8 | 25 | 0.5% |
| reporter thread | 1 | 7 | 0.1% |
| V8 platform/helper threads | 3 | 6 | 0.1% |
| script watchdog | 1 | 3 | 0.1% |

### Categories

| Category | Samples | Share |
|---|---:|---:|
| socket and event-loop syscalls | 2,003 | 40.1% |
| TLS and crypto | 0 | 0.0% |
| gzip and other content decoding | 0 | 0.0% |
| HTTP/2 framing and HPACK (h2 crate, bt_engine::http::h2_client) | 0 | 0.0% |
| HTTP/1.1 lean connection and transport read-ahead (bt_engine::lean, http::read_ahead) | 147 | 2.9% |
| JavaScript execution in V8 (JIT code, interpreter, builtins) | 92 | 1.8% |
| V8 garbage collection | 14 | 0.3% |
| V8 other (compile, IC, runtime, handles, microtasks) | 285 | 5.7% |
| Rust side of the script bridge | 250 | 5.0% |
| request preparation and HTTP client outside the transport | 601 | 12.0% |
| checks and extraction (regex, assert, extract, UTF-8, JSON) | 9 | 0.2% |
| metrics and results (metrics, sink, writer, local DB, hdrhistogram, zstd) | 254 | 5.1% |
| allocation (malloc, free, realloc, calloc, VM) | 335 | 6.7% |
| memmove/memcpy/bzero/memset | 502 | 10.1% |
| tokio runtime and timers | 324 | 6.5% |
| other and unattributed | 173 | 3.5% |

TLS, gzip and h2 are 0% because the workload is plain HTTP/1.1 with 256-byte uncompressed responses.

Socket and event-loop syscalls by call:

| Function (nearest matching frame) | Share |
|---|---:|
| `recvfrom` | 19.62% |
| `sendto` | 18.82% |
| `kevent` | 1.68% |
| `open` | 0.02% |

`recvfrom` by caller: `LeanConn::exchange` 14.0% (the read of the response), `LeanConn::is_alive` 5.5% (the check before a pooled connection is reused,
the call that card H1 describes). `sendto` is entirely `TcpStream::try_write`.

Rust side of the script bridge, by function:

| Function (nearest matching frame) | Share |
|---|---:|
| `bt_engine::exec::User::js_flow_inner::{closure}` | 1.34% |
| `exec::User::js_flow_inner::{closure}::{closure}` | 0.40% |
| `unsafe extern "C" fn(_) - _ as v8::support::CFnFrom>::mapping::c_fn` | 0.36% |
| `bt_engine::exec::User::seed_vars` | 0.32% |
| `bt_engine::script::Engine::flow_resume` | 0.30% |
| `User::js_flow_inner::{closure}::{closure}::{closure}` | 0.30% |
| `bt_engine::script::flow::engine::global_function` | 0.24% |
| `bt_engine::script::Engine::flow_start` | 0.24% |
| `js_flow_inner::{closure}::{closure}::{closure}::{closure}` | 0.22% |
| `bt_engine::script::Engine::flow_state` | 0.22% |
| `bt_engine::script::runtime::Watch::end` | 0.18% |
| `bt_engine::script::flow::ops` | 0.16% |

Inclusive share of samples with the function anywhere on the stack: `js_flow_inner` 86.77%, `pending_operation` 2.79%, `flow_resume` 2.20%, `record_http` 1.20%, `flow_close` 0.80%, `sleep` 0.68%, `flow_state` 0.66%, `global_function` 0.48%, `site_shape` 0.26%, `Watch::end` 0.18%, `Watch::start` 0.14%, `store_vars` 0.12%.

Request preparation and HTTP client outside the transport, top functions:

| Function (nearest matching frame) | Share |
|---|---:|
| `bt_engine::http::Client::send::{closure}` | 2.47% |
| `http::Client::once::{closure}::{closure}` | 1.22% |
| `bt_engine::exec::User::request_with_hook::{closure}` | 1.04% |
| `url::parser::Parser::after_double_slash` | 0.84% |
| `bt_engine::exec::User::send_http::{closure}` | 0.66% |
| `idna::uts46::Uts46::process_innermost` | 0.50% |
| `url::host::Host::parse_cow` | 0.46% |
| `bt_engine::http::Client::headers` | 0.40% |
| `idna::uts46::Uts46::to_ascii_from_cow` | 0.36% |
| `httparse::parse_headers_iter_uninit` | 0.30% |

### 40 largest leaf symbols

| # | Leaf symbol | Category | Share |
|---:|---|---|---:|
| 1 | `__recvfrom` | syscalls | 19.52% |
| 2 | `__sendto` | syscalls | 18.82% |
| 3 | `_platform_memmove` | copy | 8.92% |
| 4 | `mach_absolute_time` | http | 4.87% |
| 5 | `_xzm_xzone_malloc_tiny` | allocation | 1.92% |
| 6 | `kevent` | syscalls | 1.68% |
| 7 | `_xzm_free_main` | allocation | 1.60% |
| 8 | `core::hash::sip::Hasher::write` | metrics | 1.28% |
| 9 | `bt_engine::exec::User::js_flow_inner::{closure}` | bridge | 1.16% |
| 10 | `runtime::time::handle::Handle::process_at_time` | tokio | 1.12% |
| 11 | `_platform_memcmp` | metrics | 1.12% |
| 12 | `core::ptr::drop_glue` | lean | 1.12% |
| 13 | `_platform_memset` | copy | 1.06% |
| 14 | `tokio::sync::notify::NotifiedProject::poll_notified` | tokio | 1.06% |
| 15 | `V8 JIT code (unsymbolicated addresses, all)` | js | 0.82% |
| 16 | `<deduplicated_symbol>` | allocation | 0.72% |
| 17 | `bt_engine::http::Client::send::{closure}` | http | 0.58% |
| 18 | `pthread_mutex_lock` | tokio | 0.58% |
| 19 | `_tlv_get_addr` | http | 0.58% |
| 20 | `http::Client::once::{closure}::{closure}` | http | 0.56% |
| 21 | `clock_gettime` | http | 0.54% |
| 22 | `bt_writer_db::pump` | metrics | 0.52% |
| 23 | `idna::uts46::Uts46::process_innermost` | http | 0.50% |
| 24 | `_malloc_zone_malloc` | allocation | 0.50% |
| 25 | `bt_engine::exec::User::send_http::{closure}` | http | 0.48% |
| 26 | `pthread_mutex_unlock` | tokio | 0.48% |
| 27 | `run_controlled::{closure}::{closure}::{closure}::{closure}` | other | 0.46% |
| 28 | `bt_engine::lean::Parser::head` | lean | 0.42% |
| 29 | `std::hash::random::RandomState::hash_one` | metrics | 0.42% |
| 30 | `url::parser::Parser::after_double_slash` | http | 0.38% |
| 31 | `idna::uts46::Uts46::to_ascii_from_cow` | http | 0.36% |
| 32 | `v8::internal::(anonymous namespace)::Invoke` | v8other | 0.34% |
| 33 | `unsafe extern "C" fn(_) - _ as v8::support::CFnFrom>::mapping::c_fn` | bridge | 0.34% |
| 34 | `_free` | allocation | 0.32% |
| 35 | `bt_engine::exec::User::seed_vars` | bridge | 0.32% |
| 36 | `v8::internal::GlobalHandles::Create` | v8other | 0.32% |
| 37 | `bt_engine::lean::LeanConn::exchange::{closure}` | lean | 0.32% |
| 38 | `httparse::parse_headers_iter_uninit` | http | 0.30% |
| 39 | `stream::stream::next::Next::poll` | bridge | 0.30% |
| 40 | `std::sys::pal::unix::time::Timespec::sub_timespec` | http | 0.30% |

### Allocation and memmove contexts

Allocation. Total 6.71% of samples. Five largest calling contexts (first caller outside the allocator, copy and `alloc`/`core` wrapper frames):

| Caller | Share of all samples |
|---|---:|
| `bt_engine::http::Client::headers` | 1.00% |
| `bt_engine::exec::User::js_flow_inner::{closure}` | 0.50% |
| `bt_engine::http::Client::send::{closure}` | 0.48% |
| `futures_util::stream::futures_unordered::FuturesUnordered::release_task` | 0.44% |
| `bt_engine::exec::jsflow::pending_operation` | 0.42% |

By owning category of the stack above the allocator or copy: http 3.27%, bridge 1.76%, metrics 0.54%, other 0.50%, v8other 0.24%, allocation 0.16%, lean 0.16%.

memmove (memmove and memcpy only; `memset` 1.1% and `bzero` 0.1% are in the category but not here). Total 8.92% of samples. Five largest calling contexts (first caller outside the allocator, copy and `alloc`/`core` wrapper frames):

| Caller | Share of all samples |
|---|---:|
| `bt_engine::exec::User::send_http::{closure}` | 3.41% |
| `bt_engine::exec::jsflow::pending_operation` | 2.24% |
| `User::js_flow_inner::{closure}::{closure}::{closure}` | 1.46% |
| `bt_engine::http::Client::send::{closure}` | 0.76% |
| `bt_engine::exec::User::request_with_hook::{closure}` | 0.28% |

By owning category of the stack above the allocator or copy: http 4.61%, bridge 4.01%, metrics 0.20%, v8other 0.06%, lean 0.04%.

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
  The Rust v0 demangling is `llvm-cxxfilt` plus a heuristic for module paths; closure names stay anonymous (`{closure}`), so some rows (the `js_flow_inner` closures) cannot be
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
    python3 benches/typescript/run.py --out results/2026-12-04-m3-mixed --binary $W/bt-bench-cand/target-prof/release/bt \
      --server $W/bt-bench-cand/target/release/examples/mock_https --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 1 --cooldown 3
    # cheap native
    python3 tools/watch_attach.py --match native-1-current/breaktest.config.ts --delay 5 --duration 20 --out OUT/cheap/cpu.trace &
    python3 benches/typescript/cheap.py --out results/2026-12-04-m3-cheap --binary $W/bt-bench-cand/target-prof/release/bt \
      --server $W/bt-bench-cand/target/release/examples/bench_target --pairs 1 --cases native --startup-runs 0
    # export and analyse
    xctrace export --input OUT/mixed/cpu.trace --xpath '/trace-toc/run[@number="1"]/data/table[@schema="time-profile"]' --output OUT/mixed/tp.xml
    python3 -I tools/analyze.py mixed OUT/mixed/tp.xml profiles/2026-12-04-m3   # same for cheap
    python3 -I tools/extra.py mixed OUT/mixed/tp.xml                            # clock, SipHash, memcmp, libz callers

`tools/load.py` needs Xcode's `llvm-cxxfilt` (path inside the file). Raw outputs in `profiles/2026-12-04-m3/`: `{mixed,cheap}-analysis.json` (all tables, per-thread and
per-category-by-thread rows, 25 detail rows per category), `-analysis.txt`, `-extra.json`, `-capture-info.json`.
