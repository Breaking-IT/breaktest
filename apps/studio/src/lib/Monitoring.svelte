<script lang="ts">
  import { untrack } from "svelte";
  import Dropdown from "./Dropdown.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import type { Tick } from "./backend";
  import { refreshStreams, series, overviewWidth, charts, plotSeries, bucketPoints, type Snapshot, type Calculation } from "./monitoring";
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

  // Coverage belongs to one response, including streams with no samples.
  const coverage = new WeakMap<Snapshot, Set<string>>();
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
    async function load(poll = false) {
      try {
        const data = await Promise.all(
          keys.map(async (id, i) => {
            // Only timer callbacks read the current selection. The initial
            // effect must not reset pagination when the selection changes.
            const streams = poll ? refreshStreams(bindings[i] ?? []) : [];
            const snapshot = await invoke<Snapshot | null>("monitoring_read", { path: project, id, streams });
            if (snapshot) coverage.set(snapshot, new Set(streams));
            return snapshot;
          }),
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
      if (refresh && !canceled) timer = setTimeout(() => load(true), 2000);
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
  const bindings = $derived(
    sets.map((set) => [...new Set([...wanted].flatMap((k) => set.get(k)?.streams ?? []))]),
  );
  $effect(() => {
    let cancelled = false;
    const requests = catalog.map((snapshot, i) => {
      const streams = bindings[i];
      if (!snapshot || streams.every((k) => coverage.get(snapshot)?.has(k)))
        return Promise.resolve(snapshot);
      const lines = [...sets[i].values()].filter(l => wanted.has(l.key));
      const overview = live || sharedZoom || Object.values(zooms).some(Boolean)
        ? undefined : overviewWidth(lines, width);
      return readStreams(ids[i], streams, path, overview);
    });
    // Never re-bucket a previous overview while switching widths or modes.
    if (untrack(() => sources.some(s => s?.data.overview))) sources = [];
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
  async function readStreams(id: string, streams: string[], path: string, overviewSeconds?: number) {
    let combined: Snapshot | null = null;
    for (let i = 0; i < streams.length; i += 256) {
      const part = await invoke<Snapshot | null>("monitoring_read", {
        path,
        id,
        streams: streams.slice(i, i + 256),
        overviewSeconds,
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
      <button aria-label="Previous charts" title="Previous charts" disabled={!activePage} onclick={() => (page = activePage - 1)}>‹</button>
      <span>Charts {activePage * pageSize + 1}–{activePage * pageSize + visible.length} of {groups.length}</span>
      <button aria-label="Next charts" title="Next charts" disabled={activePage + 1 >= pages} onclick={() => (page = activePage + 1)}>›</button>
    </nav>{/if}
{/snippet}
<div class="monitor">
  {#if error}<p role="alert">{error}</p>
  {:else if !sources.length && !catalog.length}<p>Loading monitoring data…</p>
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
        <Dropdown
          aria-label="Machine"
          value={target}
          options={[{ value: "", label: "All machines" }, ...targets.map((id) => ({ value: id, label: id }))]}
          onchange={(id) => {
            target = id;
            resetFilter();
          }}
        />
        <input
          type="search"
          aria-label="Filter metrics"
          placeholder="Find a metric or device"
          bind:value={search}
          oninput={resetFilter}
        />
        <Dropdown
          class="metric"
          aria-label="Focus metric"
          value={selected}
          options={[{ value: "", label: "All metrics" }, ...choices.map((l) => ({ value: l.key, label: l.target + " · " + l.title }))]}
          onchange={(key) => {
            selected = key;
            page = 0;
          }}
        />
        {#if current && current.kind !== "cpu"}
          <Dropdown
            aria-label="Calculation"
            value={modes[current.key] ?? ""}
            options={[
              { value: "", label: "Automatic · " + (current.paired ? "mean" : ["counter", "sum"].includes(current.kind) ? "rate" : "raw") },
              { value: "raw", label: "Raw" },
              { value: "rate", label: "Rate / second" },
              { value: "change", label: "Change" },
              ...(current.paired ? [{ value: "mean", label: "Interval mean" }] : []),
            ]}
            onchange={(mode) => {
              const key = current!.key;
              if (mode) modes[key] = mode as Calculation;
              else delete modes[key];
              delete units[key];
            }}
          />
          <Dropdown
            aria-label="Display unit"
            value={display}
            options={[
              { value: "", label: ["B", "B/s"].includes(current.unit) ? "Automatic" : current.unit || "Original units" },
              ...(current.unit === "B"
                ? [{ value: "MiB", label: "MiB" }]
                : ["s", "s/s"].includes(current.unit)
                  ? [{ value: "ms", label: current.unit.endsWith("/s") ? "ms/s" : "ms" }]
                  : !current.unit
                    ? [{ value: "%", label: "Ratio as %" }]
                    : []),
            ]}
            onchange={(unit) => (units[current!.key] = unit)}
          />
        {/if}
        <span class="dim count">{current ? 1 : choices.length} series</span>
        {@render paging()}
      </div>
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
  }
  .filters,
  nav {
    display: flex;
    align-items: center;
    gap: 6px 8px;
  }
  .filters {
    flex-wrap: wrap;
    margin-bottom: 8px;
    font-size: 12px;
  }
  .count,
  nav {
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }
  nav {
    margin-inline-start: auto;
    font-size: 12px;
  }
  nav button {
    padding: 3px 9px;
  }
  .monitor > nav {
    justify-content: flex-end;
    margin-top: 8px;
  }
  .filters input {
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
  .filters > :global(.metric) {
    flex: 1 1 150px;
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
