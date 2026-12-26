import type { RunDetail, Tick } from "./backend.ts";
import { autoChartInterval, browserNote, needsChartWindow, runSeries, type Series, type Unit } from "./live-chart.ts";

// Keep a matching metric the same color across its timing and throughput charts.
export const comparisonColors = [
  ["#3378c4", "#61a5ed"], ["#b56817", "#e6a252"], ["#258665", "#54bd94"],
  ["#8853bc", "#bb88df"], ["#a84259", "#e37d90"], ["#207e91", "#58b9c6"],
];

export const comparisonSides = ["Test A", "Test B"] as const;
const chartOrder: {key:string; unit?:Unit; title?:string}[] = [
  {key:"load-overview", unit:"VU", title:"Virtual users"},
  {key:"load-overview", unit:"errors", title:"Failed samples"},
  {key:"request-overview", unit:"RPS", title:"Requests per second"},
  {key:"request-overview", unit:"ms", title:"Average response time"},
  {key:"transaction-duration"}, {key:"transaction-rate"},
  {key:"request-duration"}, {key:"request-rate"}, {key:"message-rate"},
  {key:"action-duration"},
  {key:"custom-score"}, {key:"score-rate"},
  {key:"network"},
];

export async function refineComparisonRun(run:RunDetail, width:number, query:(end:number)=>Promise<{ticks:Tick[];width:number}>) {
  const end = run.ticks.at(-1)?.seconds ?? 0;
  if (!end || !needsChartWindow(width,run.intervalSeconds)) return run;
  try {
    const chart = await query(end);
    return {...run, ticks:chart.ticks, intervalSeconds:chart.width};
  } catch {
    return run;
  }
}

export function comparisonGraphs(runs: readonly [RunDetail, RunDetail], interval = 0) {
  const nativeWidth = Math.max(...runs.map(run => run.intervalSeconds));
  const chartsFor = (run: RunDetail, width: number) =>
    runSeries(run.ticks, width, run.summary.metricsPrecision, 0, run.intervalSeconds, {alreadyBucketed:width === run.intervalSeconds, measuredIntervals:true, rateSeconds:run.summary.rateSeconds});
  const autoWidth = Math.max(nativeWidth, ...runs.map(run => autoChartInterval(run.ticks)));
  const width = Math.max(interval || autoWidth, nativeWidth);
  const graphs = runs.map(run => {
    const graph = chartsFor(run, width);
    return {...graph, ends: graph.starts.length ? [...graph.starts.slice(1), graph.end] : []};
  });
  const axis = graphs.reduce((a, b) => a.end >= b.end && a.times.length ? a : b);
  const pairCharts = (order: typeof chartOrder) => order.flatMap(({key, unit, title}) => {
    const panels = graphs.map(graph => graph.charts.find(chart => chart.key === key));
    const panel = panels.find(panel => panel !== undefined);
    if (!panel) return [];
    const byName = panels.map((panel, index) => new Map(
      (graphs[index].times.length ? panel?.series ?? [] : [])
        .filter(series => unit === undefined || series.unit === unit)
        // A run that recorded no transferred bytes has no throughput line, not an empty one.
        .filter(series => key !== "network" || series.values.some(value => value != null))
        .map(series => [series.name, series] as const),
    ));
    const names = [...new Set(byName.flatMap(map => [...map.keys()]))].sort();
    if (!names.length) return [];
    const series = names.flatMap((name, index) => comparisonSides.flatMap((label, side): Series[] => {
      const source = byName[side].get(name);
      if (!source) return [];
      const {starts, ends} = graphs[side];
      return [{
        ...source, name: unit ? label : `${name} (${label})`,
        color: comparisonColors[index % comparisonColors.length][side],
        times: ends,
        comparison: {group:name, side: side === 0 ? 0 : 1, starts},
      }];
    }));
    return [{key, title: title ?? panel.title, legendLabel: panel.legendLabel, series}];
  });
  return { charts: pairCharts(chartOrder), resourceCharts: pairCharts([{key:"cpu"}, {key:"host-cpu"}, {key:"memory"}, {key:"neoload-cpu"}, {key:"neoload-jvm"}, {key:"neoload-os"}]), end: axis.end, times: axis.times, width, nativeWidth, autoWidth };
}

/** The resource charts' note for the runs whose browser ran elsewhere, by side. */
export function comparisonBrowserNote(runs: readonly RunDetail[]) {
  const sides = runs.flatMap((run, side) => browserNote(run.ticks, run.summary) ? [comparisonSides[side]] : []);
  return sides.length ? `${sides.join(" and ")}: browser ran elsewhere (--browser-endpoint), its CPU and memory are not measured.` : undefined;
}
