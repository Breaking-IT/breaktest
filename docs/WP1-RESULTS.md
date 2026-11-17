> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# WP1 results — 2026-11-11

Base: `f7be086` (WP5 plus Studio backdrop). Branch: `parity/wp1-requests`.

## Delivered

- Per-user HTTP/1.1 connection limits for concurrent requests, excluding queue time from
  sample timing and response timeout; HTTP/2 and HTTP/3 share a multiplexed connection.
- Default/request response retention and request reporting policies, applied after
  extractors/assertions/hooks, with fork-compatible transaction and on-error behavior.
- Original HTTP/1.1 header spelling, including negotiated TLS and script changes.
- Scoped proxy, source address, static DNS, auth and cache settings with interned routes.
- JMX mappings for transport properties, manager scopes, response processing and ignore
  policies; explicit review notes for unsupported manager options.

Syntax and compatibility boundaries are in FEATURES.md (removed with the YAML format; see git history).

## Corpus

| Measure | Before WP1 | After WP1 |
|---|---:|---:|
| Files read and converted | 440 | 440 |
| Requests emitted | 92,756 | 92,756 |
| Plans passing `bt check` | 318 | 318 |
| Plans with nothing left to review/convert/translate | 91 | 91 |
| Pending DNS manager instances | 35 | 0 |
| Pending auth manager instances | 21 | 0 |
| Pending cache manager instances | 10 | 0 |

DNS managers now have 7 converted and 28 review instances; auth has 8 converted and 13
review instances; cache has 10 review instances. Manager support exposes no additional
check failures. The same 464 distinct scripts (2,642 uses) await translation. This is
conversion/static-check coverage, not live execution against recorded websites.

[Before](corpus-scoreboard-wp1-before.md) · [After](corpus-scoreboard-wp1-after.md).
Only aggregate counts are committed; private corpus data stays outside the repository.

## Functional verification

97 tests passed with `cargo test -p bt-engine -p bt-plan -p bt-import -p bt-cli`.
The ten new local HTTP tests cover bounded concurrency and queue timing, HTTP/2
multiplexing, first-request HTTPS/HTTP/1.1 header casing, retention with and without body
analysis, scoped proxy/source/hosts/auth, reporting and transaction/on-error behavior.
Additional CLI coverage verifies retained validation bodies and filtered CSV output;
importer coverage checks scoped manager settings and sibling isolation. Auth prefix
variables and empty catch-all prefixes match at runtime. Schemas were regenerated for
local verification; generated schema files are left to the integration branch.

## Performance

Linux aarch64 in Docker on Apple M4 Pro, target pinned to cores 0–3 and load generator
to cores 4–7. The quick regression rig passed all **20 measured budget entries** with zero
failed requests. The unchanged budget file has 16 additional entries not exercised by
this quick run (10k/50k CPU and larger memory populations); this is not a full-scale
throughput claim. The rig uses six-second CPU runs and 1k/3k-user memory populations.

| Protocol | CPU at nominal 1k RPS (µs/request) | CPU at nominal 5k RPS | Memory at 1k / 3k users (MiB) | Incremental KiB/user |
|---|---:|---:|---:|---:|
| HTTP/1.1 | 65.49 | 33.30 | 20.38 / 20.38 | 0.00* |
| HTTPS/1.1 | 74.76 | 43.76 | 20.39 / 40.28 | 10.18 |
| HTTP/2 | 100.52 | 67.06 | 49.48 / 126.02 | 39.19 |
| HTTP/3 | 117.04 | 67.42 | 58.21 / 150.29 | 47.14 |

*The HTTP populations fit below the measured allocator/RSS floor; zero slope does not
mean zero per-user state. Achieved CPU-run rates were 893–905 and 4,434–4,541 RPS including
startup. Plain startup first-byte latency was 0.47–0.77 ms; with JavaScript 3.76–4.13 ms.

No fields were added to `User` or `Client`. A connection pool entry now owns optional
negotiation/gate state; sequential plans omit the semaphore. Header spelling maps are
shared from compiled requests and allocated only when a supplied spelling is not lowercase.
Scoped routes are interned at compile time, avoiding a settings copy per user/request.

Command:
```sh
docker run --rm --cpuset-cpus=0-7 -v /tmp:/results bt-rig-wp1 \
  --out /results/wp1-linux-quick --target-cores 0-3 --client-cores 4-7 \
  --target-threads 4 --quick --check benches/rig/budgets.json
```

[Measurements](../benches/rig/results/wp1-linux-quick.md) and
[raw numbers](../benches/rig/results/wp1-linux-quick.json).

## Combined WP1/WP2 integration

The isolated `codex/integrate-wp1-wp2` branch combines both packages. All 115 core
regression tests pass, including new coverage for implicit connection limits inside
once/choice controllers, flow setup/teardown and named fragments. Sequential-only plans
still omit the connection gate. Included files use the same recursive child traversal.

The combined corpus has 440 converted files and 135,772 emitted requests, with 274 plans
passing checks. This differs from the standalone WP1 table because WP2 now converts
previously skipped module/fragment bodies; see [WP2 results](WP2-RESULTS.md).
The initial integration left main untouched. The subsequent main merge preserves those
concurrent changes in commit `51e7106` and combines their response diagnostics with WP1/WP2.

The combined Linux quick rig also passes all **20 measured budgets**, with zero request
errors and 16 larger-scale budget entries unmeasured. See the
[combined report](WP2-RESULTS.md#combined-integration-verification-and-performance) and
[measurements](../benches/rig/results/wp1-wp2-linux-quick.md).

Main integration is verified with 117 Rust tests, 29 Studio tests, frontend/Tauri checks,
a rebuilt release CLI and the unchanged combined corpus. The preserved diagnostics pass
HTTP/1.1, HTTP/2 and HTTP/3 first-use/reuse checks alongside WP1 connection limits.
[Main merge evidence and performance caveats](WP2-RESULTS.md#main-integration-with-concurrent-response-diagnostics)
include the short-run budget failures and the passing normal-duration confirmation.
