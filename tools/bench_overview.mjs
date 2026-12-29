// Run with Node 22.18+ from the workspace root after building bench_overview.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";
import {
  charts,
  plotSeries,
  series,
} from "../apps/studio/src/lib/monitoring.ts";

const binary = "target/release/examples/bench_overview";
function read(root, mode, width) {
  const p = spawnSync(binary, [root, mode, String(width)], {
    maxBuffer: 128 << 20,
  });
  assert.equal(p.status, 0, p.error?.message ?? p.stderr.toString());
  return p;
}

function render(snapshot, width) {
  const lines = series(snapshot);
  return charts([...lines.values()]).map((chart) =>
    plotSeries(chart, [lines], {}, width),
  );
}

// Validate extrema and counts independently of the plotted point digest.
function verify(root, width, useOverview) {
  const raw = JSON.parse(read(root, "raw", width).stdout);
  const candidate = JSON.parse(read(root, "overview", width).stdout);
  assert.equal(!!candidate.data.overview, useOverview);
  if (!useOverview) return assert.deepEqual(candidate, raw);
  const expected = new Map();
  for (const [time, id, value] of raw.data.prometheus) {
    const key = id + "/" + Math.max(1, Math.ceil((time - raw.origin) / width));
    const s = expected.get(key) ?? [Infinity, -Infinity, 0];
    s[0] = Math.min(s[0], value);
    s[1] = Math.max(s[1], value);
    s[2]++;
    expected.set(key, s);
  }
  for (const [, id, last, , min, max, count] of candidate.data.overview) {
    const key = id + "/" + Math.max(1, Math.ceil((last - raw.origin) / width));
    assert.deepEqual([min, max, count], expected.get(key));
    expected.delete(key);
  }
  assert.equal(expected.size, 0);
  assert.deepEqual(render(candidate, width / 1000), render(raw, width / 1000));
}

function measure(root, mode, width) {
  const p = read(root, mode, width);
  const stats = JSON.parse(p.stderr);
  const start = performance.now();
  const chart = render(JSON.parse(p.stdout), Number(width) / 1000);
  const client = performance.now() - start;
  const clientMiB = process.resourceUsage().maxRSS / 1024;
  const digest = createHash("sha256")
    .update(JSON.stringify(chart))
    .digest("hex");
  return {
    ...stats,
    client,
    clientMiB,
    total: stats.backend + client,
    bytes: p.stdout.length,
    digest,
  };
}

function median(values) {
  values.sort((a, b) => a - b);
  const i = values.length / 2;
  return (values[Math.floor(i)] + values[Math.ceil(i) - 1]) / 2;
}

if (process.argv[2] === "--measure") {
  console.log(JSON.stringify(measure(...process.argv.slice(3))));
} else {
  const dir = process.argv[2] ?? "target/overview";
  const rounds = Number(process.argv[3] ?? 10);
  assert(Number.isInteger(rounds) && rounds > 0);
  mkdirSync(dir, { recursive: true });
  for (const [streams, seconds, width, scenario = "normal"] of [
    [4, 123, 30000],
    [4, 323, 30000],
    [16, 7200, 30000],
    [16, 7200, 5000],
    [64, 7200, 30000],
    [64, 7200, 5000],
    [4, 323, 1000],
    ...["gap", "null", "counter", "outage"].map((s) => [4, 323, 30000, s]),
  ]) {
    const root = join(dir, [streams, seconds, scenario].join("-"));
    // Publish only complete stores. A loaded machine can exhaust the
    // writer's flush retries while generating a large synthetic fixture.
    for (let attempt = 0; !existsSync(root); attempt++) {
      const temp = mkdtempSync(root + ".tmp-");
      const result = spawnSync(
        binary,
        [temp, "generate", String(streams), String(seconds), scenario],
        { encoding: "utf8" },
      );
      if (result.status === 0) {
        renameSync(temp, root);
        break;
      }
      rmSync(temp, { recursive: true, force: true });
      if (attempt >= 2 || !result.stderr?.includes("429 dataset flush backlog"))
        throw result.error ?? new Error(result.stderr);
    }
    const eligible =
      scenario === "normal" && width >= 5000 && streams * seconds >= 1000;
    verify(root, width, eligible);
    if (!eligible) {
      console.log("Raw fallback verified", scenario, seconds, width);
      continue;
    }
    const samples = { raw: [], overview: [] };
    let reference;
    for (let i = 0; i <= rounds; i++) {
      for (const mode of i % 2 ? ["raw", "overview"] : ["overview", "raw"]) {
        const p = spawnSync(process.execPath, [
          ...process.execArgv,
          process.argv[1],
          "--measure",
          root,
          mode,
          String(width),
        ]);
        assert.equal(p.status, 0, p.stderr.toString());
        const result = JSON.parse(p.stdout);
        reference ??= result.digest;
        assert.equal(result.digest, reference);
        if (i) samples[mode].push(result);
      }
    }
    writeFileSync(
      join(root, width + ".json"),
      JSON.stringify(samples, null, 2),
    );
    console.log(streams, seconds, width);
    for (const key of [
      "read",
      "backend",
      "client",
      "total",
      "bytes",
      "rss",
      "clientMiB",
    ]) {
      const [a, b] = Object.values(samples).map((rows) =>
        median(rows.map((r) => r[key])),
      );
      console.log(
        key,
        a.toFixed(2),
        b.toFixed(2),
        (100 * (b / a - 1)).toFixed(1) + "%",
      );
    }
  }
}
