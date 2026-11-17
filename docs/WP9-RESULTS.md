> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# WP9 Studio forms — 2026-11-11

Base: `5be1110`. Branch: `codex/wp9-studio`.

Studio's UI mode now exposes the WP1–WP5 plan features through typed, schema-backed
fields. Existing request tabs, body/header editing and script editors remain in place.

- Request advanced settings cover response retention/reporting, scoped authorization,
  proxy, fixed hosts, cache freshness and source address; defaults expose connection limits.
- Extractors have a method selector (whole source, regex, JSONPath, header, CSS, XPath,
  boundary), input source/variable, match selection, required/fallback behavior, namespaces
  and XML fragment controls. Editing legacy `match`/`source` migrates only the edited field.
- Assertions retain nested and combined checks: status lists/classes, negation, header
  checks, alternate inputs, size ranges and duration limits. “Add a check” exposes more
  checks without flattening objects into text.
- Workloads expose model, start delay, rate limits, scope and lifecycle settings; a dedicated
  schedule editor adds ramps and holds. Starting a schedule explicitly replaces the fixed
  workload's users/ramp/duration/rate fields. Scenarios expose order and setup/teardown.
- Forms support lifecycle step lists, choice branches, once/percent/time-box/group,
  fragment calls, loop actions, synthetic/timed samples, CSV controls, counters and random
  variables. Every new step is in the add menu; fragments can be created and reordered.
  The `once` controller is a step sequence, rather than an object with a `steps` key.
- YAML and form inputs suggest all native template functions, with signatures and argument
  caret placement. Variable hints include lifecycle and branch outputs, counters, random
  variables, loop indexes, extracted lists and called fragments (with recursion bounded).
- Browser preview outlines now expose the same relevant node paths as native Studio,
  including settings, workloads, fragments and nested branch/lifecycle children.

Field edits mutate YAML nodes individually: unrelated keys, comments and typed values
remain intact. Text fields preserve strings such as `001`, `false` and empty extractor
fallbacks. Nested forms share one parsed document; recursive sections and list items are
instantiated only when expanded. Large flow step lists start collapsed.

## Verification

- `pnpm check`: no errors or warnings.
- `pnpm test`: 42 passing tests, including nine new cases for schema traversal, typed
  editing, const-based enum choices, comment/unknown-field preservation, aliases, nested checks, once/fragment
  movement, function/variable hints and preview outline paths.
- `pnpm build`: passes; Vite retains its existing large-chunk advisory.
- `bt check apps/studio/tests/fixtures/parity.yaml`: no errors; the fixture intentionally
  demonstrates sequential order with one workload, producing the informational warning.
- Parent agent browser review verified nested negation rendering and native keyboard edits
  round-trip to YAML without losing the status-list assertion or other request fields.

No engine behavior or per-user runtime path changed. Full integration/performance checks
are handled with WP10 by the parent agent. JMX import/report UI is owned by the concurrent
WP7 implementation; this package does not invent or duplicate its report contract.
