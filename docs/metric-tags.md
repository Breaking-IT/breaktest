# Metric tags in BreakTest

Use tags to group measurements by a small number of repeated values. This example marks HTTP requests and custom samples from a purchase flow. The transaction gets the payment tag too.

```ts
import {defineProject, flow} from "breaktest";

export const buy = flow({name: "Purchase", tags: {device: "mobile"}}, async vu => {
  await vu.transaction("purchase", async () => {
    await vu.get("/checkout", {
      tags: {operation: "read"},
      metadata: {correlation: String(vu.vars.correlation ?? "")}
    });
    vu.sample("processing", 8, {tags: {stage: "validate"}});
  }, {tags: {service: "payment"}});
});

export default defineProject({
  tags: {env: "qa"},
  profiles: {local: {default: true, http: {baseUrl: "http://localhost:8000"}}},
  tests: {
    smoke: {
      duration: "30s",
      tags: {build: "2026.12"},
      flows: [{flow: buy, loops: 1}],
      thresholds: [
        {scope: "request", metric: "p95Ms", tags: {service: "payment"}, lte: 500},
        {scope: "transaction", metric: "errorPct", tags: {service: "payment"}, lt: 1}
      ]
    }
  }
});
```

Project defaults are overridden by the selected test, then flow, enclosing transactions and finally the HTTP request or custom sample. Inner values override a matching key. Values must be strings. Scripts can compute them at runtime. Select the test when compiling multi-test projects with per-test tags via the Rust API.

Each set supports up to 64 keys, each up to 64 ASCII characters matching `[A-Za-z_][A-Za-z0-9_.-]*`. Values are limited to 1024 UTF-8 bytes. Built-in names `time`, `sampler`, `transaction`, `location`, `success`, `status`, `source` and `run_id` are reserved. Put high-cardinality correlation values in per-sample `metadata`, which is stored separately without creating a series per value. Avoid secrets in both.

Tagged threshold rules require combined aggregation. All specified user tags must match exactly. An optional name and enclosing transaction narrow the selection further. An empty selection fails the rule. Threshold recording pools samples into one histogram per rule, including distributed runs. Existing unfiltered reports keep their original grouping. Custom samples retain their existing separate status in engine threshold accounting.

The tag API covers scripted HTTP, custom samples and transactions. Browser network events and socket operations have no new per-event options. The CSV schema is unchanged. The database writer requires native_v2 for tagged writes and will fail an unsupported write. Untagged batches continue to use native_v1 or the existing COPY transport. For DB queries see the matching BreakTest DB documentation on `requests_by_tag`, `transactions_by_tag` and `request_metadata`.

## Development and verification

This branch uses local Cargo patches for the matching `breaktest-db` and `bt-ingest` crates. Check out the `codex/metric-tags` DB branch next to this checkout as `../breaktest-db-tags`. Before release, publish compatible versions and replace the local patches with those dependencies.

```sh
cargo test -p bt-engine --lib -p bt-writer-db -p bt-writer-csv -p bt-sink
cargo test -p bt-plan --test check --test typescript
cargo build --manifest-path ../breaktest-db-tags/Cargo.toml --release
BREAKTEST_DB_BIN="$PWD/../breaktest-db-tags/target/release/breaktest-db" \
  cargo test -p bt-engine --test breaktest_db --test metric_tags -- --test-threads=1
cargo test --release -p bt-writer-db bench_tag_collection -- --ignored --nocapture
```

The collection microbenchmark compares the current writer's untagged and tagged paths. It rotates the order of three cases over nine runs of two million rows per case. On the development Mac, median collector costs were 12.80 ns per row untagged, 12.79 ns with one prepared two-key tag set and 27.09 ns with 100 rotating prepared sets. The first two results are indistinguishable at this precision. These figures isolate request and series collection in the native writer. They exclude JavaScript, label resolution, sink staging, serialization, transmission and database work. Dynamic values, more distinct series, metadata and additional threshold rules all have costs. Rerun the benchmark on your target machine.
