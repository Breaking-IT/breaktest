<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import type { Tick } from "./backend";
  import { series, charts, plotSeries, bucketPoints, type Snapshot, type Calculation } from "./monitoring";
  import { comparisonColors } from "./run-comparison";
  import LiveChart from "./LiveChart.svelte";
  import { graphColumns } from "./GraphColumns.svelte";
  import { createChartCursor } from "./chart-crosshair";
  import type { TimeRange } from "./chart-time";
  import type { Series } from "./live-chart";
  const chartCursor = createChartCursor();
  let page = $state(0);
  let zooms = $state<Record<string, TimeRange>>({});
  let sharedZoom = $state<TimeRange | null>(null);
  function zoomAll(range: TimeRange | null) {
    zooms = {};
    sharedZoom = range;
  }
  const pageSize = 12;
  let {
    path,
    ids,
    live = false,
    liveSeconds,
    absolute = false,
    onTimeChange,
    width,
    focusStream = "",
    ticks = [],
  }: {
    path: string;
    ids: string[];
    live?: boolean;
    liveSeconds?: number;
    absolute?: boolean;
    onTimeChange?: (absolute: boolean) => void;
    width: number;
    focusStream?: string;
    ticks?: Tick[][];
  } = $props();
  let catalog = $state.raw<(Snapshot | null)[]>([]);
  let sources = $state.raw<(Snapshot | null)[]>([]),
    error = $state(""),
    selected = $state(""),
    search = $state("");
  let modes = $state<Record<string, Calculation>>({}),
    units = $state<Record<string, string>>({});

  let target = $state("");
  $effect(() => {
    const requestedStream = focusStream;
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
    page = 0;
    selected = "";
    zoomAll(null);
    async function load() {
      try {
        const data = await Promise.all(
          keys.map((id) => invoke<Snapshot | null>("monitoring_read", { path: project, id, streams: [] })),
        );
        if (!canceled) {
          catalog = data;
          if (requestedStream && data[0]) {
            target =
              [...series(data[0], {}, new Set()).values()].find((l) => l.streams.includes(requestedStream))
                ?.target ?? "";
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
  const sets = $derived(catalog.map((s) => series(s, modes, new Set())));
  const targets = $derived([...new Set(sets.flatMap((s) => [...s.values()].map((l) => l.target)))].sort());
  const choices = $derived(
    [...new Map(sets.flatMap((s) => [...s])).values()].filter(
      (l) =>
        (!target || l.target === target) &&
        (l.target + " " + l.title).toLowerCase().includes(search.toLowerCase()),
    ),
  );
  const current = $derived(choices.find((l) => l.key === selected));
  const groups = $derived(charts(current ? [current] : choices, units));
  const pages = $derived(Math.ceil(groups.length / pageSize));
  const activePage = $derived(Math.max(0, Math.min(page, pages - 1)));
  const visible = $derived(groups.slice(activePage * pageSize, (activePage + 1) * pageSize));
  const wanted = $derived(new Set(visible.flatMap((g) => g.lines.map((l) => l.key))));
  $effect(() => {
    let cancelled = false;
    const requests = catalog.map((snapshot, i) => {
      const streams = [...new Set([...wanted].flatMap((k) => sets[i].get(k)?.streams ?? []))];
      if (!snapshot || !streams.length || streams.some((k) => snapshot.data[k.split("/")[0]]?.length))
        return Promise.resolve(snapshot);
      return readStreams(ids[i], streams, path);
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
  async function readStreams(id: string, streams: string[], path: string) {
    let combined: Snapshot | null = null;
    for (let i = 0; i < streams.length; i += 256) {
      const part = await invoke<Snapshot | null>("monitoring_read", {
        path,
        id,
        streams: streams.slice(i, i + 256),
      });
      if (!part) continue;
      if (!combined) combined = part;
      else
        for (const k of Object.keys(part.data)) {
          if (k !== "catalog" && k !== "events")
            combined.data[k] = (combined.data[k] ?? []).concat(part.data[k]);
        }
    }
    return combined;
  }
  const data = $derived(wanted.size ? sources.map((s) => series(s, modes, wanted)) : []);
  const lastReading = $derived(
    data.map((set) => [...set.values()].reduce((n, l) => Math.max(n, l.points.at(-1)?.time ?? 0), 0)),
  );
  const end = $derived(Math.max(1, ...lastReading, ...ticks.map((ts) => ts.at(-1)?.seconds ?? 0)));
  const display = $derived(units[current?.key ?? ""] ?? "");
  const response = $derived(
    ticks.map((ts) => ({
      points: bucketPoints(ts.map((t) => {
        const requests = t.rows.filter((r) => r.kind === "request");
        const n = requests.reduce((s, r) => s + r.count, 0);
        return { time: t.seconds, weight: n, value: n ? requests.reduce((s, r) => s + r.count * r.avgMs, 0) / n : null };
      }), width),
    })),
  );
  const latency = $derived(
    response.map((r, i): Series => ({
      name: ids.length > 1 ? (i ? "B" : "A") : "Requests",
      unit: "ms",
      comparison: ids.length > 1 ? { side: i as 0 | 1, group: "Requests", starts: [] } : undefined,
      color: ids.length > 1 ? comparisonColors[0][i] : undefined,
      times: r.points.map((p) => p.time),
      values: r.points.map((p) => p.value),
      min: r.points.reduce<number | null>(
        (a, p) => (p.value === null ? a : Math.min(a ?? p.value, p.value)),
        null,
      ),
    })),
  );
  function resetFilter() {
    page = 0;
    selected = "";
  }
</script>

{#snippet graph(id: string, title: string, lines: Series[])}
  {#if lines.length}
    <LiveChart
      {chartCursor}
      {title}
      legendLabel="Metric"
      series={lines}
      times={lines.find((l) => l.times?.length)?.times ?? []}
      running={liveSeconds !== undefined}
      {liveSeconds}
      starts={[]}
      reportedEnd={end}
      startMs={sources[0]?.origin ?? 0}
      {absolute}
      {onTimeChange}
      timingDecimals={3}
      zoom={zooms[id] ?? sharedZoom}
      anyZoom={!!sharedZoom || Object.keys(zooms).length > 0}
      onZoom={(r) => (zooms[id] = r)}
      onZoomAll={zoomAll}
      onReset={() => zoomAll(null)}
    />
  {/if}
{/snippet}
{#snippet paging()}
  {#if pages > 1}<nav aria-label="Chart pages">
      <button disabled={!activePage} onclick={() => (page = activePage - 1)}>Previous</button>
      Charts {activePage * pageSize + 1}–{activePage * pageSize + visible.length} of {groups.length}
      <button disabled={activePage + 1 >= pages} onclick={() => (page = activePage + 1)}>Next</button>
    </nav>{/if}
{/snippet}
<div class="monitor">
  <header>
    <h2>System monitoring</h2>
    <span class="dim">{live ? "Live · " : ""}{current ? 1 : choices.length} series</span>
  </header>
  {#if error}<p role="alert">{error}</p>
  {:else if !sources.length}<p>Loading monitoring data…</p>
  {:else}
    {#each sources as source, i}
      {#if !source && (live || ids.length > 1)}<p class="dim">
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
    {#if targets.length}
      <div class="filters">
        <select aria-label="Machine" bind:value={target} onchange={resetFilter}
          ><option value="">All machines</option>{#each targets as id}<option value={id}>{id}</option
            >{/each}</select
        >
        <input
          type="search"
          aria-label="Filter metrics"
          placeholder="Find a metric or device"
          bind:value={search}
          oninput={resetFilter}
        />
        <select aria-label="Focus metric" bind:value={selected} onchange={() => (page = 0)}>
          <option value="">All metrics</option>
          {#each choices as l}<option value={l.key}>{l.target} · {l.title}</option>{/each}
        </select>
        {#if current && current.kind !== "cpu"}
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
            <option value="">{["B", "B/s"].includes(current.unit) ? "Automatic" : current.unit || "Original units"}</option>
            {#if current.unit === "B"}<option value="MiB">MiB</option>
            {:else if ["s", "s/s"].includes(current.unit)}<option value="ms"
                >ms{current.unit.endsWith("/s") ? "/s" : ""}</option
              >
            {:else if !current.unit}<option value="%">Ratio as %</option>{/if}
          </select>
        {/if}
      </div>
      {@render paging()}
      {#if !choices.length}<p>No matching metrics.</p>{/if}
      <div
        class="charts"
        style:grid-template-columns={$graphColumns === "auto"
          ? undefined
          : "repeat(" + $graphColumns + ", minmax(0,1fr))"}
      >
        {#each visible as g (g.id)}
          {@render graph(g.id, g.title, plotSeries(g, data, units, width))}
        {/each}
        {#if latency.some((l) => l.values.some((v) => v != null))}{@render graph(
            "requests",
            "Mean request duration",
            latency,
          )}{/if}
      </div>
      {@render paging()}
    {/if}
  {/if}
</div>

<style>
  .monitor {
    min-width: 0;
    padding: 10px 0;
  }
  header,
  .filters,
  nav {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    margin-bottom: 12px;
  }
  h2 {
    font-size: 17px;
    margin: 0;
  }
  nav {
    justify-content: flex-end;
  }
  .filters input,
  .filters select {
    background: var(--bg);
    color: inherit;
    border: 1px solid var(--line);
    border-radius: 5px;
    min-width: 0;
    max-width: 100%;
    padding: 6px;
    font: inherit;
  }
  .filters input,
  .filters select[aria-label="Focus metric"] {
    flex: 1 1 170px;
  }
  .charts {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 480px), 1fr));
    gap: 6px;
  }
  details {
    margin-bottom: 10px;
  }
  [role="alert"] {
    color: #e76c70;
  }
</style>
