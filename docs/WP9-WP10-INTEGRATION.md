> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# WP9 / WP10 integration — 2026-11-11

Base: `5be1110`. WP9 landed as `d505d87` and `b07a2db`; WP10 core as `e247226`,
Studio bridge as `878168a`. Work packages were implemented in separate worktrees and
reviewed together without editing the concurrent WP6 engine API or WP7 importer.

## Functional verification

- Workspace Rust suite after core integration: 188 passing tests. The subsequent Studio
  bridge integration passes all nine Studio tests (six new bridge tests plus three
  existing ones). No test failures. The real BreakTest DB test requires an external
  binary and was not exercised against a running store in this integration.
- Combined frontend: 44 passing tests, Svelte check with zero errors/warnings, production
  build passes. Existing large-bundle advisory remains; static Tauri imports also produce
  an ineffective-dynamic-import advisory in the combined build.
- Independent MCP client smoke on the integrated binary: handshake, 27-tool discovery,
  outline, comment-preserving scalar edit, stale-edit rejection, static check, validation
  against a local HTTP server, response search, traversal refusal and clean shutdown.
  A separate script probe extracts a value from supplied response JSON into variables.
- Browser review: nested `not` assertions, workload ramp addition and rate-scope enum
  selection all survive the UI → YAML round trip. Review found and fixed const-based
  enum rendering. Browser preview now includes workload/settings/fragment outline nodes.
- `bt schema` and `bt schema --fragment` regenerated output matches both checked-in
  schemas byte for byte. `git diff --check` passes.
- Full corpus before/after results are identical: 440 files imported, 135,772 requests,
  376 check-clean plans, 93 with nothing left to review. The refreshed scoreboard reflects
  earlier WP3/WP4 improvements; WP9/WP10 do not claim that increase from the stale 274 count.

## Remaining acceptance

[WP9 results](WP9-RESULTS.md) and [WP10 results](WP10-RESULTS.md) describe exact coverage.
WP7 owns JMX report UI and translation cache integration; WP6 supplies the final script
API declarations. Full Codex/Claude imported-Demo repair acceptance remains pending those
integrations and real client exercise. No paid external-agent execution was performed.
Windows bridge privacy and additional agent launch adapters are not implemented.

## Performance

The required quick rig was run on macOS before and after integration against the existing
Linux budgets, while other development work was active. These are diagnostic runs, not
controlled Linux performance acceptance. No budget was weakened. See the appended results
below; a failing baseline does not prove that every after-run difference is harmless.

Both quick runs exit 1 against the unchanged budgets. The baseline also has an HTTP/3
memory-run request failure; the integrated run has zero request errors, but exceeds HTTPS,
HTTP/2 and HTTP/3 CPU-at-1k budgets and HTTP/2 memory budgets. Sixteen full-size budget
measurements are not exercised by quick mode.

| Measurement | Before | After |
|---|---:|---:|
| http CPU at 1k, µs/request | 73.83 | 66.86 |
| https CPU at 1k, µs/request | 69.51 | 84.39 |
| h2 CPU at 1k, µs/request | 74.68 | 114.86 |
| h3 CPU at 1k, µs/request | 139.66 | 176.26 |

The higher CPU values remain unresolved performance evidence; these uncontrolled runs
cannot establish a regression or a no-regression result. A quiet pinned-core Linux run
is still needed for performance acceptance. Engine request execution and per-user state
were not modified by these work packages.

[Before metrics](../benches/rig/results/2026-11-11-macos-arm64-wp9-wp10/before.md) ·
[After metrics](../benches/rig/results/2026-11-11-macos-arm64-wp9-wp10/after.md). Machine,
commit and raw measurements are in the adjacent JSON files.
