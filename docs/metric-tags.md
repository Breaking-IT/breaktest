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

## Editing and reviewing tags

In Studio, select a flow, transaction or request in the explorer. Flows and
requests have a **Tags** tab. A transaction shows its tags below its name.
Enter a name and a value, then select **Add tag**. Change a field to update a
tag, or select **✕** to remove it. While you type, Studio suggests the names
used elsewhere in the project, and then the values used with that name, the
most used first. You can still enter a new one. Studio writes each change to the script and
leaves the other options as they are.

The list also shows the tags already set on the project, the flow and
enclosing transactions, and which of them are overridden. Tests can set tags
too. Those are not listed, because several tests can run the same flow. A
value can use a variable, such as `${vu.vars.region}`. This does not work on
a flow, whose tags are set before any user starts. Tags that the script
builds with code, such as `{ ...common }`, are shown but edited in the code
view.

In the Studio threshold editor, expand **Filter by tags** under a combined
or named rule. Enter a key and an exact value, then select **Add filter**.
All filters must match. A tagged measurement can be re-evaluated on a
saved run only when the original rule captured that metric for the same
sample scope and exact tag selection. If unavailable, Studio blocks saving
the verdict. Re-run the test with the new rule to collect its measurement.

[Metric tag reports](REPORTS.md#metric-tags) show a filtered breakdown and
comparison of groups. A native DB writer also warns once during a run if a
batch has at least 128 distinct tag sets and at least one dictionary entry
per two requests. Repeated entries from different workers do not count as
distinct sets. Use metadata for request IDs and similar values.

## Recovering from a database restart

To keep a replayable copy of outstanding batches, set `BT_DB_CHECKPOINT_REPLAY_BYTES=67108864` on each generator before starting a new run. Upgrade the server, controller and writers together. This example budgets 64 MiB per lane in addition to the queue and encoding buffers. Unset the variable or set it to zero for the default behavior. Reserve enough space for the busiest interval between checkpoints. Small budgets force extra checkpoints and a frame too large to retain stops the writer.

Keep the producer alive and let it reconnect using the same source token. The journal lives in memory. An outage that exhausts the shared 60-second retry window for a delivery can end the run. The writer verifies the recovered history, sends the missing suffix and waits for durable finish on each lane. Check `BREAKTEST_DB_REPLAY` in the logs for verified request rows and resend attempts. A successful replay can still leave unknown coverage gaps. Inspect the run snapshot before interpreting performance results. Keep independent source records if the producer can also crash.

With a compatible DB the writer automatically shares one synchronous finish checkpoint across its replay lanes. Each lane still confirms its own published receipt. Single-lane writers and older replay servers retain their previous finish behavior. No new setting is needed.

The paired DB checkout documents the protocol, failure cases and benchmark in `docs/producer-replay.md` and `docs/producer-replay-bench.md`. The real producer harness is built with `cargo build --locked --release -p bt-writer-db --example checkpoint_replay`.

Upgrade the database before running tagged workloads. Against an older server, the
first tagged write can fail after load has started. For local archives, follow the
[rolling upgrade guidance](REPORTS.md#rolling-upgrades).

## Development and verification

The workspace pins the published `breaktest-db` and `bt-ingest` crates together.
When upgrading, regenerate the lockfile and check that `cargo tree -i bt-ingest`
shows one shared codec. See the [DB upgrade checks](db-upgrade.md).

The optional end-to-end tests use a standalone server. These commands build the exact server revision selected in the workspace and run the tagged and untagged paths.

```sh
# To verify rollback of untagged results with an older CLI:
cargo build --locked -p bt-cli --bin bt
python3 tools/check_result_compatibility.py target/debug/bt --previous /path/to/old/bt

cargo test --locked -p bt-engine --lib -p bt-writer-db -p bt-writer-csv -p bt-sink
cargo test --locked -p bt-plan --test check --test typescript
python3 tools/check_result_compatibility.py target/debug/bt --server --server-path-file target/db-server
BREAKTEST_DB_BIN="$(cat target/db-server)" \
  cargo test --locked -p bt-engine --test breaktest_db --test metric_tags -- --test-threads=1
cargo test --locked --release -p bt-writer-db bench_tag_collection -- --ignored --nocapture
```

The collection microbenchmark compares the current writer's untagged and tagged paths. It rotates the order of three cases over nine runs of two million rows per case. On the development Mac, median collector costs were 12.80 ns per row untagged, 12.79 ns with one prepared two-key tag set and 27.09 ns with 100 rotating prepared sets. The first two results are indistinguishable at this precision. These figures isolate request and series collection in the native writer. They exclude JavaScript, label resolution, sink staging, serialization, transmission and database work. Dynamic values, more distinct series, metadata and additional threshold rules all have costs. Rerun the benchmark on your target machine.
