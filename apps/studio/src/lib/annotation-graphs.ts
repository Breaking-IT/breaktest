// Graph annotations: notes pinned to a point (time, value) of a graph. They are stored per run in
// the shape BreakTest enterprise uses, so a run can be pushed there unchanged.

/** Studio chart key -> BreakTest enterprise graph id. */
const GRAPH_IDS: Record<string,string> = {
  "load-overview": "virtualUsers",
  "request-overview": "requestsMetrics",
  "request-duration": "responseTimesBySampler",
  "request-rate": "successfulRequestsBySampler",
  "transaction-duration": "transactionResponseTimes",
  "transaction-rate": "transactionRPS",
  "error-types": "errorCountByType",
  "cpu": "cpuUsage",
  "memory": "memoryUsage",
  "network": "networkUsage",
  "custom-duration": "customResponseTimes",
  "custom-score": "customScores",
  "custom-rate": "customRPS",
  "page-scores": "pageScores",
};
export const graphIdFor = (chartKey:string):string => Object.hasOwn(GRAPH_IDS, chartKey) ? GRAPH_IDS[chartKey] : chartKey;

/** Keep existing custom chart notes on the combined request charts.
 * Edits still target the graph that owns the note. */
export function noteKeys(key: string) {
  if (key === "request-duration") return [key, "custom-duration"];
  if (key === "request-rate") return [key, "custom-rate"];
  return [key];
}

/** The ISO UTC timestamp (with milliseconds) of `t` seconds after `startMs`. */
export const toTimestamp = (startMs:number, t:number):string => new Date(startMs + t*1000).toISOString();

/** Seconds from `startMs` to an ISO timestamp (with or without milliseconds), or null if unparsable. */
export function fromTimestamp(startMs:number, iso:string):number|null {
  let ms = new Date(iso).getTime();
  if (!Number.isFinite(ms) && typeof iso === "string" && iso.includes(" ")) ms = new Date(iso.replace(" ","T")).getTime();
  return Number.isFinite(ms) ? (ms - startMs)/1000 : null;
}

/** The y-axis a click picks: the right one only on a chart with two axes, right of the plot's middle. */
export const axisForClick = (x:number, left:number, right:number, axisCount:number):0|1 =>
  axisCount > 1 && x > (left+right)/2 ? 1 : 0;

export const roundValue = (v:number):number => Math.round(v*100)/100;
