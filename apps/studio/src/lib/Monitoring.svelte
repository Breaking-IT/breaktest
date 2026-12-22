<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import type { Tick } from "./backend";
  import { series, closest, type Line, type Snapshot, type Calculation } from "./monitoring";
  let {
    path,
    ids,
    live = false,
    ticks = [],
  }: { path: string; ids: string[]; live?: boolean; ticks?: Tick[][] } = $props();
  let catalog = $state.raw<(Snapshot | null)[]>([]);
  let sources = $state.raw<(Snapshot | null)[]>([]),
    error = $state(""),
    selected = $state(""),
    search = $state("");
  let modes = $state<Record<string, Calculation>>({}),
    units = $state<Record<string, string>>({});
  let cursor = $state<number | null>(null);
  let target = $state("");
  let refreshId = $state(0);
  let requestedStream = "";
  let importing = $state(false);
  let importStatus = $state("");
  let importError = $state("");
  let offset = $state<number | undefined>();
  type Imported = {recovered?:number; firstStream:string | null; values:number; series:number; matched:number; outside:number; missing:number};
  $effect(() => {
    void ids[0];
    importStatus = importError = "";
    offset = undefined;
  });
  async function importLogs() {
    const id = ids[0], project = path;
    importing = true;
    importStatus = importError = "";
    try {
      const result = await invoke<Imported | null>("monitoring_import_perfmon", {path:project, id, offset:offset ?? null});
      if(!result || ids[0] !== id || path !== project) return;
      importStatus = (result.values ? `Added ${result.values} readings across ${result.series} series.` : "These readings are already present.") +
        ` ${result.matched} rows inside the test window, ${result.outside} outside, ${result.missing} missing values.` + (result.recovered ? " Recovered BLG alignment in memory. Verify readings against the source." : "");
      if(result.values) {
        requestedStream = result.firstStream ?? "";
        refreshId++;
      }
    } catch (e) {
      if(ids[0] === id && path === project) importError = String(e);
    } finally { importing = false; }
  }
  $effect(() => {
    void refreshId;
    const keys = ids.slice(),
      project = path,
      refresh = live;
    let canceled = false,
      timer: ReturnType<typeof setTimeout>;
    catalog = [];
    sources = [];
    error = "";
    target = "";
    search = "";
    cursor = null;
    async function load() {
      try {
        const data = await Promise.all(
          keys.map((id) => invoke<Snapshot | null>("monitoring_read", { path: project, id, streams: [] })),
        );
        if (!canceled) {
          catalog = data;
          if (requestedStream && data[0]) {
            selected = [...series(data[0]).values()].find(l => l.streams.includes(requestedStream))?.key ?? "";
            requestedStream = "";
          }
          error = "";
        }
      } catch (e) {
        if (!canceled) error = String(e);
      }
      if (refresh && !canceled) timer = setTimeout(load, 2000);
    }
    void load();
    return () => {
      canceled = true;
      clearTimeout(timer);
    };
  });
  const sets = $derived(catalog.map((s) => series(s, modes)));
  const targets = $derived([...new Set(sets.flatMap((s) => [...s.values()].map((l) => l.target)))].sort());
  const choices = $derived(
    [...new Map(sets.flatMap((s) => [...s])).values()].filter(
      (l) =>
        (!target || l.target === target) &&
        (l.target + " " + l.title).toLowerCase().includes(search.toLowerCase()),
    ),
  );
  const current = $derived(choices.find((l) => l.key === selected) ?? choices[0]);
  $effect(() => {
    const selectedKey = current?.key;
    let cancelled = false;
    const requests = catalog.map((snapshot, i) => {
      const streams = sets[i].get(selectedKey ?? "")?.streams ?? [];
      if (!snapshot || !streams.length || streams.some((k) => snapshot.data[k.split("/")[0]]?.length))
        return Promise.resolve(snapshot);
      return invoke<Snapshot | null>("monitoring_read", { path, id: ids[i], streams });
    });
    Promise.all(requests)
      .then((values) => {
        if (!cancelled) {
          sources = values;
          error = "";
        }
      })
      .catch((e) => {
        if (!cancelled) error = String(e);
      });
    return () => {
      cancelled = true;
    };
  });
  const lines = $derived(sources.map((s) => series(s, modes).get(current?.key ?? "")));
  const end = $derived(
    Math.max(
      1,
      ...lines.map((l) => l?.points.at(-1)?.time ?? 0),
      ...ticks.map((ts) => ts.at(-1)?.seconds ?? 0),
    ),
  );
  const time = $derived(
    cursor === null ? Math.max(0, ...lines.map((l) => l?.points.at(-1)?.time ?? 0)) : Math.min(end, cursor),
  );
  const display = $derived(units[current?.key ?? ""] ?? "");
  const scale = $derived(
    display === "MiB" ? 1 / 1048576 : display === "ms" ? 1000 : display === "%" ? 100 : 1,
  );
  const unit = $derived(
    display ? display + (current?.unit.endsWith("/s") ? "/s" : "") : (current?.unit ?? ""),
  );
  const values = $derived(lines.map((l) => closest(l, time)));
  const response = $derived(
    ticks.map((ts) => ({
      interval: ts[0]?.seconds || 1,
      points: ts.map((t) => {
        const requests = t.rows.filter((r) => r.kind === "request");
        const n = requests.reduce((s, r) => s + r.count, 0);
        return { time: t.seconds, value: n ? requests.reduce((s, r) => s + r.count * r.avgMs, 0) / n : null };
      }),
    })),
  );
  const fmt = (n: number | null) =>
    n == null ? "—" : n.toLocaleString(undefined, { maximumSignificantDigits: 4 });
  function chart(data: ({ points: Line["points"] } | undefined)[]) {
    let low = 0,
      high = 0;
    for (const line of data)
      for (const p of line?.points ?? []) {
        if (p.value != null) {
          low = Math.min(low, p.value);
          high = Math.max(high, p.value);
        }
      }
    const span = high - low || 1;
    return {
      low,
      high,
      paths: data.map((line) => {
        let pen = false;
        return (
          line?.points
            .map((p) => {
              if (p.value == null) {
                pen = false;
                return "";
              }
              const command = pen ? "L" : "M";
              pen = true;
              return (
                command +
                ((p.time / end) * 800).toFixed(2) +
                " " +
                (115 - ((p.value - low) / span) * 110).toFixed(2) +
                "h0.01"
              );
            })
            .join("") ?? ""
        );
      }),
    };
  }
  const samples = $derived(chart(lines));
  const latency = $derived(chart(response));
</script>

{#snippet plot(title: string, graph: ReturnType<typeof chart>, multiplier: number, suffix: string)}
  <div class="plot">
    <strong>{title}</strong>
    <div class="axis">
      <span>{fmt(graph.high * multiplier)} {suffix}</span><span>{fmt(graph.low * multiplier)}</span>
    </div>
    <svg
      viewBox="0 0 800 120"
      preserveAspectRatio="none"
      role="img"
      aria-label={title}
      onpointermove={(e) => {
        const box = e.currentTarget.getBoundingClientRect();
        cursor = ((e.clientX - box.left) / box.width) * end;
      }}
    >
      {#each [5, 60, 115] as y}<path d={"M0 " + y + "H800"} stroke="var(--line)" />{/each}
      {#each graph.paths as d, i}<path
          {d}
          fill="none"
          stroke={i ? "#ea9233" : "#408fdd"}
          vector-effect="non-scaling-stroke"
          stroke-linecap="round"
          stroke-width="2"
          stroke-dasharray={i ? "6 4" : undefined}
        />{/each}
      <path d={"M" + (time / end) * 800 + " 0v120"} stroke="currentColor" stroke-dasharray="3 3" />
    </svg>
  </div>
{/snippet}
<div class="monitor">
  <header>
    <h2>System monitoring</h2>
    <span class="dim">{live ? "Live · " : ""}{choices.length} series</span>
    {#if !live && ids.length === 1}
      <button onclick={importLogs} disabled={importing}>{importing ? "Importing…" : "Import PerfMon…"}</button>
    {/if}
  </header>
  {#if !live && ids.length === 1}
    <details>
      <summary>PerfMon time alignment</summary>
      <p>Only readings during this test are imported. CSV, TSV and binary BLG logs are read locally.</p>
      <label>UTC offset in minutes <input type="number" min="-840" max="840" step="1" placeholder="From log" bind:value={offset} /></label>
      <span class="dim"> For UTC+01 enter 60. For UTC−08 enter −480.</span>
    </details>
    {#if importStatus}<p role="status">{importStatus}</p>{/if}
    {#if importError}<p role="alert">{importError}</p>{/if}
  {/if}
  {#if error}<p role="alert">{error}</p>
  {:else if !sources.length}<p>Loading monitoring data…</p>
  {:else}
    {#each sources as source, i}
      {#if !source}<p class="dim">
          {ids.length > 1 ? (i ? "B · " : "A · ") : ""}{live
            ? "Waiting for monitoring data…"
            : "No monitoring data in this result."}
        </p>{/if}
      {#if source?.data.events?.some((e) => !e[2].available)}
        <details>
          <summary>{ids.length > 1 ? (i ? "B · " : "A · ") : ""}Partial coverage · collection events</summary>
          {#each source.data.events as event}<div>
              {((event[0] - source.origin) / 1000).toFixed(1)}s · {event[1]} · {event[2].message}
            </div>{/each}
        </details>
      {/if}
    {/each}
    <div class="controls">
      <select aria-label="Filter by target" bind:value={target}
        ><option value="">All targets</option>{#each targets as t}<option value={t}>{t}</option
          >{/each}</select
      >
      <input aria-label="Filter series" placeholder="Filter targets and metrics" bind:value={search} />
      {#if current}
        <select
          aria-label="Metric"
          value={current.key}
          onchange={(e) => {
            selected = e.currentTarget.value;
            cursor = null;
          }}
        >
          {#each choices as item}<option value={item.key}>{item.target} · {item.title}</option>{/each}
        </select>
        {#if current.kind !== "cpu"}
          <select
            aria-label="Calculation"
            value={modes[current.key] ?? ""}
            onchange={(e) => {
              const key = current!.key;
              if (e.currentTarget.value) modes[key] = e.currentTarget.value as Calculation;
              else delete modes[key];
              delete units[key];
            }}
          >
            <option value=""
              >Automatic · {current.paired
                ? "mean"
                : current.kind === "counter" || current.kind === "sum"
                  ? "rate"
                  : "raw"}</option
            >
            <option value="raw">Raw</option><option value="rate">Rate / second</option><option value="change"
              >Change</option
            >
            {#if current.paired}<option value="mean">Interval mean</option>{/if}
          </select>
          <select
            aria-label="Display unit"
            value={display}
            onchange={(e) => (units[current!.key] = e.currentTarget.value)}
          >
            <option value="">{current.unit || "Original units"}</option>
            {#if ["B", "B/s"].includes(current.unit)}<option value="MiB"
                >MiB{current.unit.endsWith("/s") ? "/s" : ""}</option
              >
            {:else if ["s", "s/s"].includes(current.unit)}<option value="ms"
                >ms{current.unit.endsWith("/s") ? "/s" : ""}</option
              >
            {:else if !current.unit}<option value="%">Ratio as %</option>{/if}
          </select>
        {/if}
      {/if}
    </div>
    {#if current}
      <header>
        {#each values as value, i}<strong class:second={i === 1}
            >{ids.length > 1 ? (i ? "B ·" : "A ·") : ""}
            {fmt(value == null ? null : value * scale)}
            {unit}</strong
          >{/each}
        {#if values.length === 2}<span
            >Change {values[0] != null && values[1] != null
              ? fmt((values[1] - values[0]) * scale) + " " + (unit === "%" ? "percentage points" : unit)
              : "unavailable"}</span
          >{/if}
        <span>{time.toFixed(2)} s elapsed</span><button onclick={() => (cursor = null)}>Latest</button>
      </header>
      {@render plot(current.target + " · " + current.title, samples, scale, unit)}
      {#if response.some((r) => r.points.length)}{@render plot(
          "Mean request duration",
          latency,
          1,
          "ms",
        )}{/if}
      <div class="controls">
        <span>0 s</span><input
          aria-label="Elapsed seconds"
          type="range"
          min="0"
          max={end}
          step="0.01"
          value={time}
          oninput={(e) => (cursor = e.currentTarget.valueAsNumber)}
        /><span>{end.toFixed(1)} s</span>
      </div>
      {#if live && lines.some((l) => l?.points.length === 1 && l.points[0]?.value === null)}<p>
          Waiting for a second reading…
        </p>{/if}
      <p class="dim">Gaps indicate unavailable readings. Rates require two consecutive observations.</p>
    {:else if search}<p>No matching series.</p>{:else if sources.some(Boolean)}<p>
        Waiting for a valid sample.
      </p>{/if}
  {/if}
</div>

<style>
  .monitor {
    padding: 16px;
    overflow: auto;
    min-height: 0;
  }
  header,
  .controls {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    margin-bottom: 12px;
  }
  h2 {
    font-size: 16px;
    margin: 0;
  }
  header strong {
    color: #408fdd;
  }
  header strong.second {
    color: #ea9233;
  }
  details {
    margin: 8px 0;
    color: var(--text);
  }
  summary {
    cursor: pointer;
  }
  select,
  input {
    font: inherit;
    background: var(--bg);
    color: inherit;
    border: 1px solid var(--line);
    border-radius: 5px;
    padding: 6px;
    max-width: 100%;
  }
  select[aria-label="Metric"],
  input[type="range"] {
    flex: 1;
    min-width: 160px;
  }
  .plot {
    display: grid;
    grid-template-columns: 100px 1fr;
    gap: 10px;
    padding: 14px;
    border: 1px solid var(--line);
    border-radius: 6px;
    margin: 10px 0;
    background: var(--bg);
  }
  .plot strong {
    grid-column: 1/-1;
    overflow-wrap: anywhere;
  }
  .axis {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    font-size: 11px;
    text-align: right;
  }
  svg {
    width: 100%;
    height: 145px;
    cursor: crosshair;
  }
</style>
