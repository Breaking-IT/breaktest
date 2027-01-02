export type ImportUpdate = [stage: string, done: number, total: number];
export type ImportListener = (update: ImportUpdate) => void;

import { confirmInApp, type ConfirmRequest } from "./confirm.ts";
import { withTypeScript } from "./typescript-backend.ts";
// The Studio's link to the desktop shell. Inside Tauri it calls the Rust commands; in a plain
// browser (for interface work with `pnpm dev`) it falls back to a small stand-in.

import type { Recorded, RecordedStatus, Variable } from "./recorded.ts";
import type { FilteredCount } from "./request-filter.ts";
import type { TranslationJob, TranslationReply } from "./script-translate.ts";
import type { ModelCatalog } from "./chat-model.ts";
import { requestIds } from "./typescript-plan.ts";
import { decodeRawSamples, NO_RAW_SAMPLES, type RawSamples } from "./raw-samples.ts";
import { reportClock } from "./date-time.ts";
import { streamValidation } from "./mock-validation.ts";
import { flowIdFor, projectFlowFile } from "./app-menu.ts";
import { importedProject, newSingleFileProject, newTypeScriptProject, starterAgents, starterFlow } from "./new-project.ts";
import type { BrowserStatus, BrowserUse } from "./browser-support.ts";
import { BROWSER_SUPPORT, PREVIEW_BROWSER_USE, mockBrowserSupport } from "./mock-browser-support.ts";
import type { UpdateCheck, UpdateEvent, UpdateReport } from "./update.ts";
import { UPDATE, mockUpdate } from "./mock-update.ts";
import { createIn, renameIn, renamedPath } from "./file-actions.ts";
import type { ProjectSavedAs } from "./save-as.ts";
import urlPatternCases from "../../../../crates/bt-plan/tests/url-patterns.json" with { type: "json" };

export type Diagnostic = { severity: "error" | "warning" | "info"; code: string; message: string; file: string; line: number; column: number; path: string };
/** `path` is the place inside `file`: relative to the project folder, empty for the plan file.
 * Top-level nodes carry the explorer `section` they belong to. */
export type OutlineNode = { /** The explorer's steps view (outline-view.ts): the wrappers in the code a step was lifted out of, outermost first. */ via?: string[]; /** The explorer's steps view: a row of plain code, drawn quietly. */ quiet?: boolean; /** The code around the native call a TypeScript step is: `→ request · .text()` (nativeCall). */ wrapper?: string; /** The folder a test or profile names (folders.ts). */ folder?: string; hasAssertions?: boolean; hasExtractors?: boolean; /** The explorer's row identity, kept across checks (outline-edit.ts). */ uid?: number; canDropInside?: boolean; disabled?: "step" | "child"; kind: string; label: string; detail: string; path: string[]; file?: string; section?: string; line: number; children: OutlineNode[] };
/** `root` is the project folder: the folder of its `breaktest.config.ts`. */
export type Checked = { name: string | null; diagnostics: Diagnostic[]; outline: OutlineNode[]; tests: [string, boolean][]; root?: string | null; /** The flows and tests that drive a browser, as the engine's check found them (empty lists without any); absent when that is not known: without the engine, or a configuration that did not resolve. */ browser?: BrowserUse };
/** `bt browser install`'s progress: each line it writes, then how it ended. */
export type InstallEvent = { type: "line"; line: string } | { type: "done"; ok: boolean; cancelled: boolean; error?: string | null };

/** Identifies a node across the files of a project: its file and its place in that file. */
export function nodeKey(node: { file?: string; path: string[] }): string {
  return (node.file ? `${node.file}:` : "") + node.path.join("/");
}
/** A file or folder beside the plan; `path` is relative to the listed folder. */
export type FileEntry = { name: string; path: string; dir: boolean; size: number; /** Milliseconds since 1970, when known. */ modified?: number | null; children: FileEntry[] };
/** The file tree as explorer nodes. Their path sets them apart from a flow that is a whole file. */
export function fileNodes(entries: FileEntry[]): OutlineNode[] {
  return entries.map((entry) => ({ kind: entry.dir ? "folder" : "file", label: entry.name, detail: entry.dir ? "" : String(entry.size), path: ["@file"], file: entry.path, section: "files", line: 1, children: fileNodes(entry.children) }));
}
export type Opened = { path: string; text: string; checked: Checked };
/** The first bytes of a file and its size. When the file goes on (`truncated`), `text` ends
 *  after its last whole line, so a CSV file's head holds whole records only. */
export type FileHead = { text: string; size: number; truncated: boolean };
/** `text` as the head of a file `maxBytes` long at most (`FileHead`); `size` counts characters. */
export function headOf(text: string, maxBytes: number): FileHead {
  if (text.length <= maxBytes) return { text, size: text.length, truncated: false };
  const end = text.lastIndexOf("\n", maxBytes - 1);
  return { text: text.slice(0, end < 0 ? maxBytes : end + 1), size: text.length, truncated: true };
}
/** The start of a file: read on its own where the transport can, else cut from the whole file. */
export function readHead(api: Pick<Backend, "readFile" | "readFileHead">, path: string, maxBytes: number): Promise<FileHead> {
  return api.readFileHead ? api.readFileHead(path, maxBytes) : api.readFile(path, false).then((text) => headOf(text, maxBytes));
}

export type ResponseStats = {
  dnsMs: number | null; connectionMs: number | null; sslMs: number | null;
  source: string | null; destination: string | null; tlsVersion: string | null;
  reused: boolean; ttfbMs: number; waitMs?: number; overheadMs?: number; priorMs?: number; gapMs?: number; receiveMs: number; totalMs: number;
  /** The body's bytes on the wire; null for a browser response whose count Chromium does not give
   *  (HTTP/2 or HTTP/3 with the flow's block patterns on, compressed, no Content-Length). */
  encodedBytes: number | null; decodedBytes: number | null; compression: string | null;
};

export type Sample = {
  flowId?:string; flowName?:string;
  responseDiff?: number | null;
  startMs?: number;
  startEpochMs?: number;
  transactionStartMs?: number | null;
  transactionId?: string | null;
  attemptedIp?: string | null;
  responseStats?: ResponseStats | null;
  type: "sample";
  sourcePath?: string[] | null;
  /** Resolved by Studio only for the selected validation detail. */
  actionCode?: string | null;
  kind: "request" | "transaction" | "custom";
  endMs?: number;
  latencyMs?: number;
  connectMs?: number | null;
  name: string;
  ok: boolean;
  status: number;
  ms: number;
  sent: number;
  received: number;
  transaction: string | null;
  error: string | null;
  url: string | null;
  requestHeaders: string | null;
  responseHeaders: string | null;
  responseBody: string | null;
  /** Validation runs: captured image bytes and their MIME type. */
  responseImage?: import('./response-view.ts').ResponseImage | null;
  responseBodyTruncated?: boolean | null;
  requestBody?: string | null;
  /** Validation runs: the request method as sent. */
  method?: string | null;
  /** Validation runs: a browser flow's page metric (a custom sample named after its transaction
   * or page, `Log in › LCP`): `metric` is `FCP`, `LCP`, `CLS`, `INP`, `DOMContentLoaded` or
   * `Load`, `page` its page's path; its value in its own unit, for LCP its element and
   * image URL, for a time from the navigation's start where the navigation started (on the
   * clock of `startMs`). Its `ms` holds a score (CLS) times 1000. */
  pageMetric?: { metric?: string; page?: string | null; value: number; unit: "ms" | "score"; url?: string | null; element?: string | null; navigationStartMs?: number | null } | null;
  /** Validation runs: size in bytes of the request body as sent (absent without a body). */
  requestBodySize?: number | null;
  /** Whether the event lacks the end of the request body. */
  requestBodyTruncated?: boolean | null;
  /** Validation runs: a binary request body as base64. */
  requestBodyBase64?: string | null;
  /** A native SSE connection and the events or receives that reference it. */
  sseOpening?: number;
  sseSource?: number;
  protocol?: string | null;
  /** The `id` of the request (the wire name stays `rec`): its recording is in the store beside the plan. */
  rec?: string | null;
  /** The user's variables after the request (validation runs). */
  variables?: Variable[] | null;
  /** Validation runs, a browser request: Chromium's resource type (`document`, `script`,
   * `stylesheet`, `image`, `font`, `xhr`, `fetch`, …). */
  resourceType?: string | null;
  /** Enclosing transaction in the validation source. */
  ruleSource?: string[];
  /** Validation runs, a browser request the page cancelled after its response arrived
   * (aborted, or left behind by a navigation): not a failure, but its body may be incomplete. */
  aborted?: boolean;
  /** Validation runs, a browser request: Chromium's id of it, the request it redirected from
   * and what started it. Kept whole: "Save as HTTP flow" passes them to the converter. */
  requestId?: string | null;
  redirectedFrom?: string | null;
  initiator?: unknown;
  /** Validation runs, a browser request without a body to show: Chromium no longer had it,
   * or none went over the wire (a 304). */
  responseBodyUnavailable?: string | null;
  /** A light row of a browser request that opened a stream (`isStream`): the row has no headers
   * to tell. */
  stream?: boolean;
  /** Validation runs, a transaction that used the browser: the page as it ended. Without
   * `base64` when the image is larger than 1 MiB. */
  screenshot?: Screenshot | null;
  /** Validation runs, a browser transaction: what its `block` and `ignore` patterns kept out,
   * per pattern. Those requests have no rows. */
  filtered?: FilteredCount[] | null;
};
export type Screenshot = { mimeType: string; width: number; height: number; size: number; base64?: string };
export type RawPoint = [endMs:number, durationUs:number, ok?:boolean];
/** A recent error of a run: a failed request, or a failed browser transaction (`kind`
 * `transaction`, no times, its error and page URL, `screenshotHash` and `atUs` naming its
 * screenshot in the saved run). */
export type RunError = Sample & {errorType?:string;endMs:number;connectMs?:number|null;atUs?:number;screenshotHash?:string|null};
export type TickRow = {
  points?: RawPoint[]; parent?: string | null; kind: string; name: string;
  count: number; errors: number; avgMs: number; minMs?: number; maxMs: number;
  /** Cumulative percentiles through this tick. Count and timing stats above describe the interval. */
  p50Ms?: number | null; p95Ms?: number | null; p99Ms?: number | null;
  /** Successful duration in whole milliseconds and its count for this interval. */
  latencyBins?: [number, number][];
};
export type MetricsPrecision = "milliseconds" | "microseconds";
/** The latest errors of a live run in `range`, of `types` only when there are any. */
export type ErrorHistory = {type:"errorHistory";range:[number,number];types?:string[];errors?:RunError[];message?:string};
/** Whether a run's browsers were measured: bt started them, or they ran behind --browser-endpoint. Absent without a browser flow. */
export type BrowserResources = "measured" | "external";
export type Tick = {
  /** Live generator reporting interval, independent of sub-second sampling jitter. */
  generatorInterval?:number;
  logicalCpus?:number|null; browserResources?:BrowserResources;
  sentBytes?:number; receivedBytes?:number; resources?:Record<string,number>; errorTypes?:Record<string,number>; startup?:boolean; metricsPrecision?:MetricsPrecision; finished?:boolean; recentErrors?:RunError[]; droppedArrivals?: number; type: "tick"; seconds: number; users: number; requests: number; errors: number; rows: TickRow[] };
export type SummaryRow = { kind: string; name: string; parent?: string | null; count: number; errors: number; avgMs: number; minMs?: number | null; p50Ms: number|null; p95Ms: number|null; p99Ms: number|null; maxMs: number; perSecond: number; reasons: Record<string, number> };
/** The verdict on a limit of `monitoring.json`, with its machine and metric as they are shown. */
export type ServerLimit = { scope:"server"; name:string; metric:string; condition:string; limit:number; observed:number|null; passed:boolean; reason?:string };
export type Summary = { thresholdWarmupSeconds?:number; /** Dropped arrivals after the warm-up. Null when the run ended during it. */ thresholdDroppedArrivals?:number|null; tagBreakdown?:import("../../../../crates/bt-report/assets/tag-explorer.mjs").TagBreakdown; scenario?: import("./run-findings").RunScenario; runMetadata?:import("./run-findings").RunMetadata; serverLimits?:ServerLimit[]; rateSeconds?:number; logicalCpus?:number|null; browserResources?:BrowserResources; failure?:string; thresholds?: (import("./thresholds").Rule & { sampleCount?: number; limitedBelow?: number; observed: number | null; passed: boolean; reason?: string })[]; thresholdBaseline?: import("./thresholds").Observation[]; written?: {error?: string} | null; metricsPrecision?: MetricsPrecision; droppedArrivals?: number; scriptErrors?: number; /** Requests cut off because the test ended: neither samples nor failures. */ interrupted?: number; type: "summary"; seconds: number; requests: number; errors: number; rows: SummaryRow[]; startupMs: number | null; csv?: { rows?: number; error?: string } | null };
export type RawRows = Pick<TickRow,"kind"|"name"|"parent"|"points">[];
export type EngineEvent = ErrorHistory | {type:"runCreated";id:string} | {type:"savedRun";id:string;startMs:number} | {type:"workloadStarted";startMs:number;durationSeconds:number} | {type:"scatterHistory";series:ScatterSeries;points:RawPoint[]} | {type:"rawPoints";rows:RawRows} | {type:"runClock";startMs:number;metricsPrecision?:MetricsPrecision} | { type: "diagnostic"; severity: "error"; name: string; message: string; sourcePath?: string[] | null; flowId?: string; flowName?: string; transactionId?: string; transaction?: string } | { type: "phase"; message: string } | { type: "requestStart"; name: string } | Sample | Tick | Summary | { type: "engine"; path: string; pid: number } | { type: "flow"; name: string }
  /** A validation paused and resumed by hand (`pause` and `resume` control lines), and where
   * a flow then holds: before a transaction (`name`), a sleep, or a browser call (`name`). */
  | { type: "stopping"; force?: boolean } | { type: "paused" } | { type: "resumed" } | { type: "held"; at: "transaction" | "sleep" | "browser"; name?: string | null; flowId?: string; flowName?: string }
  /** A validation's page-load mark of a browser transaction, on the clock of `startMs`. */
  | { type: "browserMark"; transactionId: string; name: "domContentLoaded" | "load"; startMs: number }
  /** A validation's browser console line: what the page logged, an uncaught error, or what
   * Chromium said about it (a CORS refusal's explanation), in the transaction open then. */
  | BrowserConsoleEvent | BrowserStatsEvent | BrowserLongFrameEvent | InputsEvent | PauseEvent | WebSocketEvent | FilmstripEvent;
/** A frame a page of a browser flow presented, in a validation with `--filmstrip`: a JPEG in
 * base64 (`image`), scaled to fit 480 pixels, at `startMs` on the samples' clock; or, past the
 * flow's limit, a `dropped` marker. `page`: `p1`, `p2`, … as the request ids name them. */
export type FilmstripEvent = { type: "filmstripFrame"; page?: string; image?: string; width?: number; height?: number; dropped?: boolean; startMs: number; transactionId?: string; flowId?: string; flowName?: string };
/** The events a validation keeps for "Save as HTTP flow" and shows nowhere. */
export type ConverterEvent = InputsEvent | PauseEvent | WebSocketEvent;
/** A frame a page's WebSocket sent or received, or its close, or an event a page's event stream
 * received (`serverSentEvent`), for the converter; `requestId` is the handshake's or the
 * stream's request. */
export type WebSocketEvent = { type: "webSocketFrame" | "webSocketClosed" | "serverSentEvent"; requestId: string; startMs?: number; flowId?: string; flowName?: string; transactionId?: string; [field: string]: unknown };
/** What a browser flow was given (`vu.variables`, a data file's row, `vu.secret()`): the converter
 * puts it back as input data. A `secret` event carries the real value: it stays in the window of
 * the run, never in the detached window, the chat bridge or a file. */
export type InputsEvent = { type: "inputs"; source: "variables" | "data" | "secret"; startMs?: number; flowId?: string; flowName?: string; transactionId?: string; [field: string]: unknown };
/** A pause (`sleep`) of a browser flow, for the converter. */
export type PauseEvent = { type: "pause"; ms: number; startMs?: number; flowId?: string; flowName?: string; transactionId?: string };
/** What a browser transaction cost the browser, sent when it closes (one per transaction that
 * used the browser). `cpu` is the main-thread time of its pages between its start and end, in
 * milliseconds: script, layout and style are parts of the task time, the rest is "other".
 * `pages` is the state at its end, one entry per open page; heap sizes in bytes. */
export type BrowserStatsEvent = {
  type: "browserStats"; transactionId: string; transaction?: string; flowId?: string; flowName?: string;
  cpu: { taskMs: number; scriptMs: number; layoutMs: number; styleMs: number };
  layouts: number; styleRecalcs: number;
  pages: BrowserPageStats[];
};
export type BrowserPageStats = { page: string; elements?: number; nodes: number; listeners: number; documents: number; frames: number; heapUsed: number; heapTotal: number };
/** A long animation frame with blocking time, as it happened (it may come shortly after its
 * transaction's stats). `startMs` is on the clock of `browserMark`'s and the samples'; `blockingMs`
 * is the time over 50 ms per task. Without `transactionId` it belongs to no transaction. */
export type BrowserLongFrameEvent = {
  type: "browserLongFrame"; transactionId?: string; transaction?: string; flowId?: string; flowName?: string;
  page: string; startMs: number; durationMs: number; blockingMs: number;
  /** At most 5, longest first. */
  scripts?: LongFrameScript[];
};
export type LongFrameScript = { invoker?: string; invokerType?: string; url?: string; function?: string; durationMs: number };
export type BrowserConsoleEvent = { type: "browserConsole"; level: "error" | "warning" | "info" | "debug"; source: string; text: string; url?: string; line?: number; startMs: number; transactionId?: string; transaction?: string; flowId?: string; flowName?: string };

/** An input of a browser flow, as the converter found it: `secret`, `data` (with the data file's name) or `variables`. */
export type HarInput = { name: string; source: "secret" | "data" | "variables"; file?: string };
export type HarAnalysis = { origins: [string, string][]; requests: number; hosts: [string, number][]; uploads: string[]; explicitTransactions: boolean; /** `validation`: the HAR was made of a browser validation, of flow `flowId`. */ source?: "validation"; flowId?: string; flowName?: string; inputs?: HarInput[]; /** False when the validation ran without think time. */ recordedThinkTime?: boolean };
export type HarDelay = { mode: "asRecorded"; percent: number } | { mode: "fixed"; ms: number } | { mode: "random" | "gaussian"; minMs: number; maxMs: number } | { mode: "none" };
/** Which correlations a HAR import applies: rules unless `noRules`, generic candidates when `generic`, and the ids switched by hand. */
export type CorrelationChoice = { noRules: boolean; generic: boolean; skip: string[]; include: string[]; ruleFiles: string[] };
/** Profile variables for the think time: `min` and `max` with random and gaussian, `fixed` with fixed. They hold durations such as `5s`. */
export type ThinkVariables = { min: string; max: string; fixed: string };
export type HarOptions = { recordedOrigin?: string; baseUrl?: string; name: string; hosts: string[] | null; ignoreErrors: boolean; addIndex: boolean; idleSeconds: number; delay: HarDelay; thinkVariables?: ThinkVariables | null; uploads: "saveFiles" | "referenceOnly" | "recordedBody"; correlation?: CorrelationChoice; includeSecHeaders?: boolean; separatePreflights?: boolean; recordIds?: boolean };
/** A value from a response that later requests send, and the extractor that takes it. */
export type CorrelationProposal = { id: string; rule: string; group: string; name: string; variable: string; value: string; source: number; sourceLabel: string; targets: number[]; targetLabels: string[]; generic: boolean; enabled: boolean; extract: Record<string, unknown> | null; /** Input data of a browser validation: a secret, a data column or a variable. */ input?: "secret" | "data" | "variables" };
export type HarImported = { path: string; requests: number; transactions: number; notes: string[] };
/** A recording added to a project: `path` is the new flow file. */
export type HarProjectImported = HarImported & { flow: string };
/** A correlation rule file as stored: `data` is null while the file does not exist. */
export type StoredRules = { path: string; data: unknown; error?: string | null };
/** The built-in rules and the user's and project's own. */
export type RuleSet = { builtin: unknown; user: StoredRules; project: StoredRules | null };
/** One element of a JMX import that needs a look: names from the test plan down to it. */
export type ImportNote = { path: string; element: string; reason: string };
export type ImportReport = { sourceFormat?: string; requests: number; flows: number; review: ImportNote[]; unsupported: ImportNote[]; scripts: ImportScript[]; correlations?: string[]; manual: ManualNote[] };
/** A script the import saved beside the plan; `file` is the original source, `element` and
 * `name` the first JMeter element that carried it. */
export type ImportScript = { file: string; language: string; lines: number; uses: number; status: string; element?: string; name?: string };
/** A place in the converted TypeScript that does not say what the JMX said, marked there with a
 * `TODO(bt import)` or `REVIEW(bt import)` comment: `path` is the flow and the steps down to it. */
/** `file`: the project file with the marker, when the import wrote each flow in a module of its own. */
export type ManualNote = { path: string; element: string; status: "todo" | "approximated" | "leftOut" | "translated"; reason: string; file?: string };
/** A script of a JMX import to translate with an agent: what script-translate.ts found at its
 *  marker, the project (`breaktest.config.ts`) and the selected translation CLI. */
export type TranslateScriptRequest = TranslationJob & { project: string; agent: string; model?: string | null; effort?: string | null };
/** The agent's validated reply (translate.rs): code to apply, and `raw`, the whole reply. */
export type TranslatedScript = TranslationReply & { agent: string; seconds: number; raw: string };
/** A JMX opened by converting it: `path` is the new breaktest.config.ts beside the JMX. */
export type JmxImported = { results?: string; path: string; module?: string; summary: string; report: ImportReport };

/** A project packed into a `.btz` archive (`bt pack`): `files` are its paths in the project
 *  folder, `external` the data files left out, which a run reads from beside the archive. */
/** `results`: with the saved runs packed too, how many, and the runs left out because the engine
 *  was still writing them. */
export type PackExported = { output: string; files: string[]; total_size: number; archive_size: number; sha256: string; warnings: string[]; external?: string[]; results?: { runs: number; leftOut: string[] } };
/** A packed project unpacked into a project folder (`bt unpack`): `config` is the project's
 *  breaktest.config.ts, `copied` the left-out data files found beside the archive and copied in,
 *  `missing` the left-out data files to copy into the project by hand. */
export type PackUnpacked = { folder: string; config: string; files: string[]; copied?: string[]; missing?: string[]; engine: string };

/** What Studio asks of the desktop shell (or the browser stand-in). Opening and checking a
 * project is done here, in the front end, on top of `readFile` and `listFiles`
 * (typescript-backend.ts); the transports provide the rest (`Transport`). */
export type RunOptions = {runName:string; description:string; profile?:string | null};
export type ScatterSeries = [kind:string,name:string,parent:string|null];
export type RunStats = {count:number;errors:number;min:number|null;avg:number|null;p50:number|null;p75:number|null;p90:number|null;p95:number|null;p99:number|null;max:number|null;maxRpm?:number};
export type HistoryEdit =
  | {action:"summary"; id:string; previous:string; markdown:string}
  | {action:"thresholds"; id:string; trimOriginUs?:number; seconds?:number; results:NonNullable<Summary["thresholds"]>; serverLimits?:ServerLimit[]}
  | {action:"rename"; id:string; name:string; description:string}
  | {action:"trim"; id:string; start:number; end:number; copy:boolean}
  | {action:"clear"; id:string; raw:boolean; errors:boolean}
  | {action:"delete"; ids:string[]}
  | {action:"addAnnotation"; id:string; graph:string; annotation:{id:string; text:string; timestamp:string; value:number; yAxisIndex:number; xValue?:number}}
  | {action:"updateAnnotation"; id:string; graph:string; annotationId:string; text:string}
  | {action:"deleteAnnotation"; id:string; graph:string; annotationId:string};
/** A note pinned to a point of a graph, in BreakTest enterprise's shape. */
export type Annotation = {id:string; text:string; timestamp:string; value:number; yAxisIndex?:number; xValue?:number; createdBy?:string; createdAt?:string; updatedBy?:string; updatedAt?:string};
/** A run's notes per graph id. */
export type GraphAnnotations = Record<string,{comment:string; authors:unknown[]; annotations:Annotation[]}>;
export type RunRecord = {thresholdWarmupSeconds?:number;droppedArrivals?:number; interrupted?:number;generators?:import("./generators.svelte").Generator[];degraded?:boolean;recovered?:boolean;metricsPrecision?:MetricsPrecision;sizeBytes?:number;scriptErrors?:number;thresholds?: Summary["thresholds"];serverLimits?:ServerLimit[];id:string;name:string;description:string;test:string;/** The folder the test was in when it ran. */folder?:string;status:string;startedMs:number;endedMs?:number;trimOriginUs?:number;seconds?:number;rawCleared?:boolean;errorsCleared?:boolean;maxVus?:number;error?:string;totals?:{requests:RunStats;transactions:RunStats}};
export function resultFilename(run:RunRecord):string {
  const name = run.name.replace(/[^\p{L}\p{N}._ -]+/gu,"-").slice(0,80).replace(/^[. ]+|[. ]+$/g,"");
  return (name || "result") + "-" + run.id.slice(-8) + ".btresult";
}
export type RunDetail = { finalStatistics: Record<"requests"|"transactions", (RunStats & {name:string;parent?:string|null})[]>; startMs:number; intervalSeconds:number; ticks:Tick[]; runErrors:RunError[]; summary:Summary };

// The wire format shares series names across intervals. Expand only in the consumer.
type StoredTick = Omit<Tick, "rows"> & { rows: [number, number, number, number, number, number][] };
export type StoredDashboard = Omit<RunDetail, "ticks"> & { series: [string, string, string|null][]; ticks: StoredTick[] };
export function decodeDashboard({series,ticks,...detail}: StoredDashboard): RunDetail {
  return {...detail, ticks: ticks.map(tick => ({...tick, rows: tick.rows.map(([id,count,errors,avgMs,minMs,maxMs]) => {
    const [kind,name,parent] = series[id];
    return {kind,name,parent,count,errors,avgMs,minMs,maxMs};
  })}))};
}


export type RecorderBody = { text: string; base64?: boolean };
export type RecorderHeader = { name: string; value: string };
export type RecorderDetail = {
  revision: number;
  requestHeaders: RecorderHeader[];
  requestBody: RecorderBody | null;
  responseHeaders: RecorderHeader[] | null;
  responseBody: RecorderBody | null;
  streamed: boolean;
};

export type RecorderUpdate =
  | { kind: "transaction"; name: string }
  | { kind: "start"; id: number; method: string; url: string }
  | { kind: "finish"; id: number; status: number | null; body_bytes: number | null };

export interface Backend {
  /** A data or value file (CSV, JSON, XML) the user picks to copy into the project: its name and
   *  text. The browser preview reads it from the file picker. */
  chooseDataFile(): Promise<{ name: string; text: string } | null>;
  pickHar(): Promise<string | null>;
  pickK6(): Promise<string | null>;
  k6Import(source: { path: string } | { text: string }, manifest: string, progress?: ImportListener): Promise<{ path: string; notes: string[]; tests: string[] }>;
  pickPlaywright(): Promise<string | null>;
  /** A Playwright test, as a file (`path`) or pasted (`text`), as flows of the open project. */
  playwrightImport(source: { path?: string; text?: string }, manifest: string, progress?: ImportListener): Promise<{ path: string; notes: string[] }>;
  pickJmx(): Promise<string | null>;
  /** A NeoLoad project: its .zip export or its .nlp file; converted by the same jmxImport. */
  pickNeoLoad(): Promise<string | null>;
  neoLoadResultsPreview(path: string, progress: (counts: [number, number]) => void): Promise<{ available: number; skipped: number }>;
  jmxImport(path: string, manifest?: string, results?: boolean, progress?: ImportListener): Promise<JmxImported>;
  /** An OpenAPI 3.x or Swagger 2.0 document, as JSON. */
  pickOpenApi(): Promise<string | null>;
  /** Adds the document's operations as request functions to the project of `manifest`
   *  (`module` is then the first module of them, relative to the project), or makes a project:
   *  beside a file or in `folder` for a URL or pasted JSON.
   *  `path` in the answer is the project's configuration. */
  openapiImport(source: { path: string } | { text: string }, manifest?: string, folder?: string, progress?: ImportListener): Promise<{ path: string; module: string | null; notes: string[] }>;
  /** Coding-agent CLIs on PATH that can translate scripts; none in the browser. */
  agents(): Promise<string[]>;
  /** Asks an agent, once and without tools, to translate an imported script; nothing is written. */
  translateScript(request: TranslateScriptRequest): Promise<TranslatedScript>;
  /** The models a chat CLI offers (chat_models.rs), kept for the session unless `refresh`. */
  chatModels(agent: string, refresh: boolean): Promise<ModelCatalog>;
  pickSavePlan(suggested: string): Promise<string | null>;
  /** Where to write a packed project (`.btz`). */
  pickSavePack(suggested: string): Promise<string | null>;
  /** Packs the project of `plan` into `out` (`bt pack`); without `includeData` the CSV data
   *  files are left out of the archive and read from beside it when it runs. With
   *  `includeResults` the saved runs are packed too, so unpacking gives them back. */
  exportPack(plan: string, out: string, includeData: boolean, includeResults?: boolean): Promise<PackExported>;
  /** Where Save As writes the project of `plan`: the folder `name` in the folder `location`.
   *  Refused, with why: a name that is not one folder name, a folder that holds files, and the
   *  project's own folder or one inside it. */
  saveAsTarget(plan: string, location: string, name: string): Promise<string>;
  /** Writes the project of `plan` into `folder` (from `saveAsTarget`): its files, `buffers`
   *  (unsaved text by file path) in place of the files they belong to, and with
   *  `includeResults` its saved runs. The folder the project is in is only read. `onProgress`
   *  hears the bytes copied and their total. */
  saveAs(plan: string, folder: string, buffers: Record<string, string>, includeResults: boolean, onProgress?: (copied: number, total: number) => void): Promise<ProjectSavedAs>;
  /** A packed project (`.btz`) to open or import. */
  pickPack(): Promise<string | null>;
  /** Where the archive `path` would be unpacked (by default a new folder named after it, next
   *  to it; in a `chosen` folder that holds files, a folder of its own there), and whether
   *  that folder holds files already. */
  packUnpackTarget(path: string, chosen?: string): Promise<{ folder: string; inUse: boolean }>;
  /** Unpacks the archive into `folder`; a folder that holds files only with `replace`. */
  packUnpack(path: string, folder: string, replace: boolean): Promise<PackUnpacked>;
  /** Adds the archive's modules, data files, tests and profiles to the project of `manifest`;
   *  `path` is the first module added. */
  packImport(path: string, manifest: string): Promise<{ path: string; notes: string[] }>;
  harAnalyze(path: string): Promise<HarAnalysis>;
  /** Converts a HAR recording into a new project at `out` (its `breaktest.config.ts`): the
   *  configuration and the flow module `flows/<id>.ts`; returns the configuration's path. */
  harImport(path: string, out: string, options: HarOptions): Promise<HarImported>;
  /** Proposed correlations of a HAR recording, for the wizard's review step. */
  harCorrelations(path: string, options: HarOptions): Promise<CorrelationProposal[]>;
  /** A custom correlation rule file (JSON). */
  pickRules(): Promise<string | null>;
  /** Adds a recording to the project of `manifest` as the flow `flow`. */
  harImportProject(path: string, manifest: string, flow: string, options: HarOptions): Promise<HarProjectImported>;
  /** What was recorded for the request with this `id` of the plan. */
  recordedRead(plan: string, id: string): Promise<Recorded>;
  /** The store of recordings against the plan as it is in the editor (`buffers` as for `check`). */
  recordedStatus(plan: string, buffers: Record<string, string>): Promise<RecordedStatus>;
  /** Removes the recordings no request names; returns their ids. */
  recordedClean(plan: string, buffers: Record<string, string>, only?: string[]): Promise<string[]>;
  /** The user's and the project's rule files that exist, read after the built-in rules. */
  ruleFiles(project: string | null): Promise<string[]>;
  rulesLoad(project: string | null): Promise<RuleSet>;
  /** Checks and writes the user's or the project's rule file; returns its path. */
  rulesSave(scope: "user" | "project", project: string | null, data: unknown): Promise<string>;
  /** The values a rule finds in a sample response text. */
  rulesTest(rule: unknown, sample: string): Promise<string[]>;
  recordInterfaces(): Promise<{ name: string; address: string }[]>;
  /** Starts the recording proxy; `include` and `exclude` are host lists, comma separated. */
  recordStart(listenAddress: string, port: number, include: string, exclude: string, caDir: string, caDays: number, setup?: string): Promise<{ address: string; caPath: string }>;
  /** Starts a transaction in the recording. */
  recordMark(name: string): Promise<void>;
  recordRequestDetail(id: number, revision?: number): Promise<RecorderDetail | null>;
  recordStatus(cursor: number): Promise<RecorderUpdate[]>;
  /** Stops the recording and writes it as a HAR file; returns its path. */
  recordStop(): Promise<string>;
  /** Writes the HAR of one flow of a browser validation (`events`: its samples and inputs) beside the recordings; returns its path. */
  validationHar(events: unknown[], flow?: string): Promise<string>;
  /** Deletes a HAR `validationHar` wrote. */
  validationHarDiscard(path: string): Promise<void>;
  recordCancel(): Promise<void>;
  /** Converts pasted curl commands into a new project at `out`, laid out as `harImport`. */
  curlImport(text: string, out: string, name: string): Promise<HarImported>;
  /** `diagnostics` absent: the browser preview's stand-in, which evaluates no configuration;
   *  the interface's own diagnostics stand. `browser` absent: the configuration did not resolve. */
  configurationCheck?(plan:string,buffers:Record<string,string>):Promise<{ diagnostics?: Diagnostic[]; browser?: BrowserUse }>;
  /** For each `block` or `ignore` pattern of browser settings, why `bt check` rejects it, or null (bt-plan's url_pattern.rs). */
  browserPatternCheck?(patterns: string[]): Promise<(string | null)[]>;
  /** What is installed for browser flows (`bt browser status`); `fresh` asks the engine again instead of reusing an answer of the last seconds. */
  browserStatus?(fresh?: boolean): Promise<BrowserStatus>;
  /** Runs `bt browser install` for the user (`--headless-only` with `headlessOnly`); resolves once it started, `onEvent` gets its progress and end. */
  browserInstall?(headlessOnly: boolean, onEvent: (event: InstallEvent) => void): Promise<void>;
  browserInstallCancel?(): Promise<void>;
  /** Whether breaktest.io (or `BT_UPDATE_URL`) has a newer Studio; fails when it cannot be asked. */
  updateCheck?(): Promise<UpdateCheck>;
  /** Downloads, checks and installs `version`, then Studio starts again; resolves once it started, `onEvent` gets its progress and end. */
  updateInstall?(version: string, onEvent: (event: UpdateEvent) => void): Promise<void>;
  /** Stops an update that is still downloading. */
  updateInstallCancel?(): Promise<void>;
  /** Opens the site's download page or its list of changes in the browser. */
  updateOpenPage?(page: "download" | "changes"): Promise<void>;
  /** How the last install ended, once (its record is removed); null when there is none. */
  updateReported?(): Promise<UpdateReport | null>;
  initialPath(): Promise<string | null>;
  pickPlan(defaultPath?:string): Promise<string | null>;
  /** A project folder or a packed project (`.btz`) to open. */
  pickProject(defaultPath?:string): Promise<string | null>;
  /** A project folder (one with a breaktest.config.ts). */
  pickFolder(defaultPath?:string, title?:string): Promise<string | null>;
  createProject(parent: string, name: string): Promise<string>;
  /** Opens a TypeScript project: a `.ts` file as it is, a folder by its `breaktest.config.ts`. */
  open(path: string): Promise<Opened>;
  /** Checks `plan` (a project's `breaktest.config.ts` or a single `.ts` plan) and the files it
   * imports, reading `buffers` (unsaved text by absolute file path) instead of those files on disk. */
  preview?(plan:string,file:string,text:string): OutlineNode[] | null;
  check(plan: string, buffers: Record<string, string>): Promise<Checked>;
  readFile(path: string, trackRevision?: boolean): Promise<string>;
  /** The start of a file, at most `maxBytes` of it (`FileHead`): only that is read. */
  readFileHead?(path: string, maxBytes: number): Promise<FileHead>;
  /** Files and folders under a folder, folders first. */
  enableEditorSupport(dir: string, refreshOnly?: boolean): Promise<string>;
  listFiles(dir: string): Promise<FileEntry[]>;
  deleteFile(path: string, entry?: { root: string; manifest: string; directory: boolean }): Promise<void>;
  /** Creates the empty file `name` in `folder` (relative to the project folder `root`, empty
   * for the project folder) and answers its path relative to `root`. A taken name is refused. */
  createFile(root: string, folder: string, name: string): Promise<string>;
  /** Renames the file or folder `from` (relative to `root`) to `name` in its folder and answers
   * the new path relative to `root`. A taken name, and `manifest` or a folder holding it, are refused. */
  renameEntry(root: string, from: string, name: string, manifest: string): Promise<string>;
  /** Removes the folder `folder` (relative to `root`) and those around it below `flows/` that
   *  have nothing in them any more. */
  pruneFolder(root: string, folder: string): Promise<void>;
  /** Asks a yes/no question before something that cannot be undone, in Studio's own dialog
   *  (ConfirmDialog, rendered by the window's root). */
  confirm(question: string | ConfirmRequest): Promise<boolean>;
  save(path: string, text: string, expected?: string): Promise<void>;
  /** `headed`: a validation's browser flows show the browser's window (`bt validate --headed`).
   *  `viewport` (`WIDTHxHEIGHT`): a validation's browser flows run at that page size (`--viewport`); a load run never takes one.
   *  `filmstrip`: a validation's browser flows capture their pages' frames (`--filmstrip`).
   *  `network` (a preset or `none`): a validation's browser flows are throttled so instead of their settings (`--network`). */
  start(path: string, test: string | null, validate: boolean, onError: string | null, thinkTime?: boolean, flow?: string | null, parallel?: boolean, options?:RunOptions, headed?: boolean, viewport?: string | null, filmstrip?: boolean, network?: string | null): Promise<void>;
  /** Pauses or resumes the load schedule or validation steps. */
  pause(paused: boolean): Promise<void>;
  editResult(path:string, edit:HistoryEdit):Promise<void>;
  resultSummary(path:string,id:string):Promise<string>;
  resultAnnotations(path:string,id:string):Promise<GraphAnnotations>;
  resultLibrary():Promise<string>;
  exportResult(path:string,run:RunRecord):Promise<boolean>;
  /** Exports the whole saved run. The desktop asks for a filename and offers to open the report. */
  /** The file written, or null when the user cancelled. */
  exportReport(path:string, run:RunRecord, compare?: RunRecord):Promise<string|null>;
  /** Opens a report exported before, or its folder. */
  openReport(file:string, folder:boolean):Promise<void>;
  /** Exports runs as .btresult files: one run to a file the user picks; several either into one
   *  file the user picks (`oneFile`) or into a folder the user picks, each named by `resultFilename`.
   *  Resolves to the number of runs written (0: cancelled). */
  exportResults(path:string,runs:RunRecord[],oneFile?:boolean):Promise<number>;
  /** Imports the .btresult files the user picks, one after the other, each holding one run or
   *  several (a one-file export); a file that fails does not stop the rest. */
  importResults(path:string):Promise<{imported:RunRecord[];failed:string[]}>;
  recoverRun(path:string,id:string):Promise<RunRecord>;
  /** A run's record as it is now. Never changes the store. */
  runRecord(path:string,id:string):Promise<RunRecord>;
  history(path:string, sizes?:boolean):Promise<RunRecord[]>;
  runLog(path:string,id:string,offset:number):Promise<{lines:string[]; next:number|null}>;
  runDetail(path:string,id:string):Promise<RunDetail>;
  /** The samples of a series of a saved run in `range` (seconds from its start) or all of it: every one, or a subset spread over the period when there are millions. */
  historicalScatter(path:string,id:string,series:ScatterSeries,range?:[number,number]):Promise<RawSamples>;
  historicalChart(path:string,id:string,range:[number,number],chartWidth:number):Promise<{ticks:Tick[];start:number;width:number;observed?:[string,string,[number,number][]][]}>;
  /** Asks the running engine for its latest errors in `range` (of `types` only, when given). */
  errorRange(range:[number,number]|null,types?:string[]|null):Promise<void>;
  /** A saved run's latest errors in `range`, of `types` only when given (the errors chart's series). */
  historicalErrors(path:string,id:string,range:[number,number],types?:string[]|null):Promise<RunError[]>;
  /** The screenshot a failed browser transaction's error names, from the saved run `id`. */
  historicalScreenshot(path:string,id:string,hash:string,atUs:number):Promise<{mimeType:string;base64:string}|null>;
  historicalWindow(path:string,id:string,range:[number,number]):Promise<SummaryRow[]>;
  scatter(series:ScatterSeries|null):Promise<void>;
  stop(force?: boolean): Promise<void>;
  /** The load run Studio's own engine is on, for an interface that starts during it. */
  attachRun(): Promise<import("./run-attach.ts").AttachedRun | null>;
  /** Makes the load run of stored result `id`, which another process started, this Studio's run
   * (`attachRun`). Fails when it cannot be reached or a run is under way here. */
  followRun(path: string, id: string): Promise<void>;
  /** These listen until the function they resolve to is called. `seq` numbers what a load run
   * sends (`AttachedRun.seq`). */
  onEvent(handler: (event: EngineEvent, seq?: number) => void): Promise<() => void>;
  onLog(handler: (line: string, seq?: number) => void): Promise<() => void>;
  onExit(handler: (code: number | null) => void): Promise<() => void>;
}
/** What a transport (Tauri, the HTTP bridge, the browser stand-in) provides. */
export type Transport = Omit<Backend, "open" | "check">;

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function tauriBackend(): Promise<Transport> {
  const { invoke, Channel } = await import("@tauri-apps/api/core");
  const { listen } = await import("@tauri-apps/api/event");
  const dialog = await import("@tauri-apps/plugin-dialog");
  // The text each file had when it was last read or saved here: a save over a file that no
  // longer has it (the chat agent changed it on disk) is refused, as in the browser transport.
  const revisions = new Map<string, string>();
  const readFile = async (path: string, trackRevision = true) => { const text = await invoke<string>("read_file", { path }); if (trackRevision) revisions.set(path, text); return text; };
  const archiveFilter = [{name:"BreakTest result",extensions:["btresult"]}];
  const exportResult = async (path:string, run:RunRecord) => {
    const file = await dialog.save({defaultPath:resultFilename(run),filters:archiveFilter});
    if (!file) return false;
    await invoke("transfer_result",{path,id:run.id,file}); return true;
  };
  return {
    chooseDataFile: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "Data and value files", extensions: ["csv", "tsv", "txt", "json", "xml", "yaml", "yml"] }] });
      return typeof picked === "string" ? { name: picked.split(/[\\/]/).pop() || "data.csv", text: await readFile(picked) } : null;
    },
    initialPath: () => invoke("initial_path"),
    pickPlan: async (defaultPath) => {
      const picked = await dialog.open({ defaultPath, multiple: false, filters: [{ name: "Projects and packs", extensions: ["ts", "js", "jmx", "btz"] }, { name: "Packed projects", extensions: ["btz"] }] });
      return typeof picked === "string" ? picked : null;
    },
    pickProject: (defaultPath) => invoke("pick_project", { defaultPath: defaultPath ?? null }),
    pickFolder: async (defaultPath, title) => {
      const picked = await dialog.open({ defaultPath, title, multiple: false, directory: true });
      return typeof picked === "string" ? picked : null;
    },
    createProject: (parent, name) => invoke("create_project", { parent, name }),
    pickHar: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "HAR files", extensions: ["har"] }] });
      return typeof picked === "string" ? picked : null;
    },
    pickK6: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "k6 JavaScript", extensions: ["js", "mjs"] }] });
      return typeof picked === "string" ? picked : null;
    },
    k6Import: (source, manifest, progress) => invoke("k6_import", { ...source, manifest, progress: new Channel(progress) }),
    pickPlaywright: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "Playwright tests", extensions: ["ts", "js", "mts", "mjs"] }] });
      return typeof picked === "string" ? picked : null;
    },
    playwrightImport: ({ path, text }, manifest, progress) => invoke("playwright_import", { path: path ?? null, text: text ?? null, manifest, progress: new Channel(progress) }),
    pickJmx: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "JMeter test plans", extensions: ["jmx"] }] });
      return typeof picked === "string" ? picked : null;
    },
    neoLoadResultsPreview: (path, progress) => invoke("neoload_results_preview", { path, progress: new Channel(progress) }),
    pickNeoLoad: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "NeoLoad projects", extensions: ["zip", "nlp"] }] });
      return typeof picked === "string" ? picked : null;
    },
    jmxImport: (path, manifest, results, progress) => invoke("jmx_import", { path, manifest, results, progress: new Channel(progress) }),
    pickOpenApi: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "OpenAPI JSON", extensions: ["json"] }] });
      return typeof picked === "string" ? picked : null;
    },
    openapiImport: (source, manifest, folder, progress) => invoke("openapi_import", { ...source, manifest, folder, progress: new Channel(progress) }),
    agents: () => invoke("agent_list"),
    translateScript: (request) => invoke("translate_script", { request }),
    chatModels: (agent, refresh) => invoke("chat_models", { agent, refresh }),
    pickSavePlan: (suggested) => dialog.save({ defaultPath: suggested, filters: [{ name: "Plans", extensions: ["ts"] }] }),
    pickSavePack: (suggested) => dialog.save({ defaultPath: suggested, filters: [{ name: "Packed projects", extensions: ["btz"] }] }),
    exportPack: (plan, out, includeData, includeResults = false) => invoke("export_pack", { plan, out, includeData, includeResults }),
    saveAsTarget: (plan, location, name) => invoke("save_as_target", { plan, location, name }),
    saveAs: async (plan, folder, buffers, includeResults, onProgress) => {
      const stop = onProgress ? await listen<{ copied: number; total: number }>("save-as-progress", (event) => onProgress(event.payload.copied, event.payload.total)) : undefined;
      try { return await invoke<ProjectSavedAs>("save_as", { plan, folder, buffers, includeResults }); }
      finally { stop?.(); }
    },
    pickPack: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "Packed projects", extensions: ["btz"] }] });
      return typeof picked === "string" ? picked : null;
    },
    packUnpackTarget: (path, chosen) => invoke("pack_unpack_target", { path, chosen: chosen ?? null }),
    packUnpack: (path, folder, replace) => invoke("pack_unpack", { path, folder, replace }),
    packImport: (path, manifest) => invoke("pack_import", { path, manifest }),
    harAnalyze: (path) => invoke("har_analyze", { path }),
    harImport: (path, out, options) => invoke("har_import", { path, out, options }),
    curlImport: (text, out, name) => invoke("curl_import", { text, out, name }),
    harCorrelations: (path, options) => invoke("har_correlations", { path, options }),
    recordInterfaces: () => invoke("record_interfaces"),
    recordStart: (listenAddress, port, include, exclude, caDir, caDays, setup) => invoke("record_start", { listenAddress, port, include, exclude, caDir, caDays, setup }),
    recordMark: (name) => invoke("record_mark", { name }),
    recordRequestDetail: (id, revision) => invoke("record_request_detail", { id, revision }),
    recordStatus: (cursor) => invoke("record_status", { cursor }),
    recordStop: () => invoke("record_stop"),
    validationHar: (events, flow) => invoke("validation_har", { events, flow: flow ?? null }),
    validationHarDiscard: (path) => invoke("validation_har_discard", { path }),
    recordCancel: () => invoke("record_cancel"),
    pickRules: async () => {
      const picked = await dialog.open({ multiple: false, filters: [{ name: "Correlation rules", extensions: ["json"] }] });
      return typeof picked === "string" ? picked : null;
    },
    harImportProject: (path, manifest, flow, options) => invoke("har_import_project", { path, manifest, flow, options }),
    recordedRead: (plan, id) => invoke("recorded_read", { plan, id }),
    recordedStatus: (plan, buffers) => invoke("recorded_status", { plan, buffers }),
    recordedClean: (plan, buffers, only) => invoke("recorded_clean", { plan, buffers, only }),
    ruleFiles: (project) => invoke("rules_files", { project }),
    rulesLoad: (project) => invoke("rules_load", { project }),
    rulesSave: (scope, project, data) => invoke("rules_save", { scope, project, data }),
    rulesTest: (rule, sample) => invoke("rules_test", { rule, sample }),
    configurationCheck:(plan,buffers)=>invoke("configuration_check",{plan,buffers}),
    browserPatternCheck: (patterns) => invoke("browser_pattern_check", { patterns }),
    browserStatus: (fresh = false) => invoke("browser_status", { fresh }),
    browserInstall: async (headlessOnly, onEvent) => {
      const stop = await listen<InstallEvent>("browser-install", (e) => { onEvent(e.payload); if (e.payload.type === "done") stop(); });
      try { await invoke("browser_install", { headlessOnly }); } catch (error) { stop(); throw error; }
    },
    browserInstallCancel: () => invoke("browser_install_cancel"),
    updateCheck: () => invoke("update_check"),
    updateInstall: async (version, onEvent) => {
      const stop = await listen<UpdateEvent>("update-install", (e) => { onEvent(e.payload); if (e.payload.type === "done") stop(); });
      try { await invoke("update_install", { version }); } catch (error) { stop(); throw error; }
    },
    updateInstallCancel: () => invoke("update_install_cancel"),
    updateOpenPage: (page) => invoke("update_open_page", { page }),
    updateReported: () => invoke("update_reported"),
    readFile,
    readFileHead: (path, maxBytes) => invoke("read_file_head", { path, maxBytes }),
    enableEditorSupport: (dir, refreshOnly = false) => invoke("enable_editor_support", { dir, refreshOnly }),
    listFiles: (dir) => invoke("list_files", { dir }),
    deleteFile: async (path, entry) => {
      await invoke("delete_file", { path, entry });
      revisions.delete(path);
      if (entry?.directory) for (const file of revisions.keys()) if (file.startsWith(path + "/")) revisions.delete(file);
    },
    createFile: (root, folder, name) => invoke("create_project_file", { root, folder, name }),
    renameEntry: async (root, from, name, manifest) => {
      const to = await invoke<string>("rename_project_entry", { root, from, name, manifest });
      // A save to the new path still refuses to write over changes made on disk meanwhile.
      const source = `${root}/${from}`, target = `${root}/${to}`;
      for (const [file, text] of [...revisions]) {
        const moved = renamedPath(file, source, target);
        if (moved) { revisions.delete(file); revisions.set(moved, text); }
      }
      return to;
    },
    pruneFolder: (root, folder) => invoke("prune_project_folder", { root, folder }),
    confirm: confirmInApp,
    save: async (path, text, expected = revisions.get(path)) => { await invoke("save_plan", { path, text, expected: expected ?? null }); revisions.set(path, text); },
    start: (path, test, validate, onError, thinkTime = false, flow = null, parallel = false, options, headed = false, viewport = null, filmstrip = false, network = null) => invoke("start", { ...options, proxy: localStorage.getItem("bt-proxy") || null, flow, parallel, path, test, validate, onError, thinkTime, headed, viewport: validate ? viewport : null, filmstrip: validate && filmstrip, network: validate ? network : null }),
    pause: (paused) => invoke("validation_pause", { paused }),
    editResult: (path,edit) => invoke("edit_result", {path,edit}),
    resultSummary: (path,id) => invoke("result_summary", {path,id}),
    resultAnnotations: (path,id) => invoke("result_annotations", {path,id}),
    resultLibrary: () => invoke("result_library"),
    exportResult,
    openReport: (file,folder) => invoke("open_report", {file,folder}),
    exportReport: (path,run,compare) => invoke("export_report", {path,id:run.id,compare:compare?.id,name:compare ? "Compare-"+run.name+"-"+compare.name : run.name,startedMs:run.startedMs,clock:reportClock((compare ? [run,compare] : [run]).map(r=>r.startedMs))}),
    exportResults: async (path,runs,oneFile=false) => {
      if (runs.length === 1) return await exportResult(path,runs[0]) ? 1 : 0;
      if (oneFile) {
        const file = await dialog.save({defaultPath:`breaktest-results-${runs.length}-runs.btresult`,filters:archiveFilter});
        if (!file) return 0;
        await invoke("transfer_result",{path,file,ids:runs.map(run => run.id)});
        return runs.length;
      }
      const folder = await dialog.open({directory:true,multiple:false,title:`Export ${runs.length} results to`});
      if (typeof folder !== "string") return 0;
      const {join} = await import("@tauri-apps/api/path");
      for (const run of runs) await invoke("transfer_result",{path,id:run.id,file:await join(folder,resultFilename(run))});
      return runs.length;
    },
    importResults: async path => {
      const picked = await dialog.open({multiple:true,filters:archiveFilter});
      const files = picked == null ? [] : Array.isArray(picked) ? picked : [picked];
      const imported:RunRecord[] = [], failed:string[] = [];
      for (const file of files) {
        try { imported.push(...await invoke<RunRecord[]>("transfer_result",{path,file})); }
        catch (error) { failed.push(`${file.split(/[\\/]/).pop()}: ${String(error)}`); }
      }
      return {imported,failed};
    },
    recoverRun: (path,id) => invoke("result_history",{path,id,record:true}),
    runRecord: (path,id) => invoke("result_history",{path,id,record:false}),
    history: (path,sizes) => invoke("result_history", {path,sizes}),
    runLog: (path,id,logOffset) => invoke("result_history",{path,id,logOffset}),
    runDetail: (path,id) => invoke<StoredDashboard>("result_history", {path,id}).then(decodeDashboard),
    historicalScatter: (path,id,series,range) => invoke<ArrayBuffer>("result_history",{path,id,series,range}).then(decodeRawSamples),
    historicalChart: (path,id,range,chartWidth) => invoke("result_history",{path,id,range,chartWidth}),
    errorRange: (range,types) => invoke("error_range",{range,types:types ?? null}),
    historicalErrors: (path,id,range,types) => invoke("result_history",{path,id,range,errors:true,types:types ?? null}),
    historicalScreenshot: (path,id,screenshot,atUs) => invoke("result_history",{path,id,screenshot,atUs}),
    historicalWindow: (path,id,range) => invoke("result_history",{path,id,range}),
    scatter: series => invoke("scatter", {series}),
    stop: (force = false) => invoke("stop", { force }),
    followRun: (path, id) => invoke("follow_run", { path, id }),
    attachRun: () => invoke("run_attach", { distributed: false }),
    onEvent: (handler) => listen<EngineEvent & {seq?:number}>("bt-event", (e) => handler(e.payload, e.payload.seq)),
    onLog: (handler) => listen<{line:string;seq?:number}>("bt-log", (e) => handler(e.payload.line, e.payload.seq)),
    onExit: (handler) => listen<number | null>("bt-exit", (e) => handler(e.payload)),
  };
}

// ---- Stand-in for a plain browser -------------------------------------------------------

/** The browser preview's project: a config, two flow files and data files, kept in memory. */
const PREVIEW = "ts-preview";
const PREVIEW_CONFIG = `${PREVIEW}/breaktest.config.ts`;
const previewFiles = (): Map<string, string> => new Map([
  [PREVIEW_CONFIG, `import { defineProject, env } from "breaktest";
import { browse } from "./flows/browse";
import { checkout } from "./flows/checkout";
import { shopBrowser } from "./flows/shop-browser";

export default defineProject({
    name: "Shop",
    profiles: {
        local: {
            default: true,
            http: { baseUrl: "http://localhost:8080" },
            browser: {
                viewport: { width: 1440, height: 900 },
                // The lab sets its own limit.
                timeout: env("BROWSER_TIMEOUT", "15s"),
                block: ["google-analytics.com", "*.doubleclick.net"],
                context: { locale: "en-GB" },
            },
        },
    },
    tests: {
        load: { duration: "1m", flows: [{ flow: browse, loops: 1 }, { flow: checkout, loops: 1 }, { flow: shopBrowser, loops: 1 }] },
    },
});
`],
  [`${PREVIEW}/flows/shop-browser.ts`, `import { flow } from "breaktest";

export const shopBrowser = flow({
    name: "Shop in a browser",
    overrides: {
        browser: { viewport: { width: 390, height: 844 }, context: { isMobile: true, hasTouch: true } },
    },
}, async (vu) => {
    const page = await vu.page();
    await vu.transaction("Open shop", () => page.goto("/"));
});
`],
  [`${PREVIEW}/flows/browse.ts`, `import { flow } from "breaktest";

export const browse = flow({ name: "Browse" }, async (vu) => {
    await vu.transaction("Open homepage", async () => {
        await vu.get("/api/home", { id: "p3c6", name: "Homepage", query: { lang: "en" }, extract: { csrf: { from: "body", jsonpath: "$.csrf" } } });
        await vu.sleep({ random: { min: "1s", max: "3s" } });
    });
    await vu.get("/api/cart", { name: "Cart", headers: { "X-CSRF": "t-0a11" }, query: { user: "7" } });
});
`],
  [`${PREVIEW}/flows/checkout.ts`, `import { flow } from "breaktest";

export const checkout = flow({ name: "Purchase" }, async (vu) => {
    await vu.post("/api/checkout", { id: "c7d2", headers: { "Content-Type": "application/json" }, json: { email: "anna@example.com" }, check: { status: 201 } });
});
`],
  [`${PREVIEW}/data/users.csv`, "email,password\nanna@example.com,secret\nbob@example.com,hunter2\n"],
  [`${PREVIEW}/data/products.csv`, "sku;name\nA1;\"Lamp; small\"\n"],
]);
/** The files under `folder` as the explorer lists them: folders first, then files, by name. */
function previewEntries(files: Map<string, string>, folder: string): FileEntry[] {
  const root: FileEntry[] = [];
  for (const [path, text] of [...files].filter(([path]) => path.startsWith(`${folder}/`)).sort(([a], [b]) => a.localeCompare(b))) {
    const parts = path.slice(folder.length + 1).split("/");
    let level = root;
    parts.forEach((name, i) => {
      const at = parts.slice(0, i + 1).join("/");
      let entry = level.find((e) => e.path === at);
      if (!entry) { entry = { name, path: at, dir: i < parts.length - 1, size: i < parts.length - 1 ? 0 : text.length, children: [] }; level.push(entry); }
      level = entry.children;
    });
  }
  const order = (list: FileEntry[]): FileEntry[] => [...list.filter((e) => e.dir), ...list.filter((e) => !e.dir)].map((e) => ({ ...e, children: order(e.children) }));
  return order(root);
}

/** Where the engine says a request ran: `@ts`, the module, its UTF-8 span and the file's SHA-256. */
async function previewSourcePaths(file: string, text: string): Promise<string[][]> {
  const digest = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text))), (byte) => byte.toString(16).padStart(2, "0")).join("");
  const bytes = (at: number) => new TextEncoder().encode(text.slice(0, at)).length;
  const { typescriptOutline } = await import("./typescript-plan.ts");
  const requests: { source: { start: number; end: number } }[] = [];
  const visit = (nodes: OutlineNode[]) => { for (const node of nodes) { if (node.kind === "request") requests.push(node as unknown as { source: { start: number; end: number } }); visit(node.children); } };
  visit(typescriptOutline(text, file).outline);
  return requests.map((r) => ["@ts", file, String(bytes(r.source.start)), String(bytes(r.source.end)), digest]);
}

// `?stream=<requests>` makes the preview's validation take its time: that many requests, in
// transactions, arriving one after the other.
const STREAM = Number(new URLSearchParams(globalThis.location?.search ?? "").get("stream")) || 0;
// `&browser` makes it a browser flow's: page loads with screenshots, resource types, a 304
// revalidation, late requests and page-load marks.
const BROWSER_STREAM = new URLSearchParams(globalThis.location?.search ?? "").has("browser");
const BIG_MB = Number(new URLSearchParams(globalThis.location?.search ?? "").get("big")) || 0;
// `?csv=<MB>` adds a generated data file of about that size, `data/big.csv`, to the project.
const CSV_MB = Number(new URLSearchParams(globalThis.location?.search ?? "").get("csv")) || 0;
/** Generated rows (`id,email,token,amount`) up to about `mb` megabytes. */
export function generatedCsv(mb: number): string {
  const rows = ["id,email,token,amount"];
  let size = rows[0].length + 1;
  for (let i = 1; size < mb * 1_000_000; i++) {
    const row = `${i},user${i}@example.com,${(i * 2654435761 % 4294967296).toString(16).padStart(8, "0")},${(i % 9973) / 100}`;
    rows.push(row);
    size += row.length + 1;
  }
  return rows.join("\n") + "\n";
}

let previewRules: unknown = null;

/** What the real importer says about think time variables (browser preview only). */
function previewThinkNotes(options: HarOptions): string[] {
  const names = options.thinkVariables;
  const delay = options.delay;
  if (!names || (delay.mode !== "fixed" && delay.mode !== "random" && delay.mode !== "gaussian")) return [];
  const text = (ms: number) => (ms >= 1000 && ms % 1000 === 0 ? `${ms / 1000}s` : `${ms}ms`);
  const list = delay.mode === "fixed" ? `\`${names.fixed}\` (${text(delay.ms)})` : `\`${names.min}\` (${text(delay.minMs)}) and \`${names.max}\` (${text(delay.maxMs)})`;
  return [`the pause between transactions is set by the profile variables ${list}; change them there or per profile (durations, e.g. 5s or 1500ms)`];
}

function previewBackend(): Transport {
  let recorderUpdates: RecorderUpdate[] = [];
  const files = previewFiles();
  if (CSV_MB > 0) files.set(`${PREVIEW}/data/big.csv`, generatedCsv(CSV_MB));
  let onEvent: (event: EngineEvent) => void = () => {};
  let onExit: (code: number | null) => void = () => {};
  let timer: ReturnType<typeof setInterval> | undefined;
  let stopStream: (() => void) | undefined;
  let pauseStream: ((paused: boolean) => void) | undefined;
  const names = ["Homepage", "Cart", "Pay"];
  // The preview's store of recordings: two the requests of the project use, one nothing uses.
  const store = new Map<string, Recorded>([
    ["p3c6", { version: 1, id: "p3c6", source: "shop.har", startedAt: "2026-11-10T10:00:00.000Z",
      request: { method: "GET", url: "http://localhost:8080/api/home?lang=en", httpVersion: "HTTP/1.1", headers: ["Host: localhost:8080", "User-Agent: Mozilla/5.0 Chrome/131", "Accept: application/json", "Accept-Language: en-GB"], body: null },
      response: { status: 200, statusText: "OK", httpVersion: "HTTP/1.1", headers: ["Content-Type: application/json", "Date: Tue, 10 Nov 2026 10:00:00 GMT", "X-Shop-Version: 41", "Content-Length: 118"], body: { mimeType: "application/json", size: 118, text: '{"user":{"id":7,"name":"anna"},"categories":["shoes","hats"],"csrf":"t-0a11","banner":{"title":"Autumn sale","until":"2026-11-30"}}' } },
      timings: { total: 48.2, dns: 1.1, connect: 9.4, send: 0.3, wait: 31.0, receive: 6.4 } }],
    ["c7d2", { version: 1, id: "c7d2", source: "shop.har", startedAt: "2026-11-10T10:00:04.000Z",
      request: { method: "POST", url: "http://localhost:8080/api/checkout", httpVersion: "HTTP/2", headers: [":authority: localhost:8080", "Accept: application/json", "Content-Type: application/json", "Cookie: session=s-41ab"], body: { mimeType: "application/json", size: 28, text: '{"email":"anna@example.com"}' } },
      response: { status: 201, statusText: "Created", httpVersion: "HTTP/2", headers: ["Content-Type: application/json", "Location: /api/orders/ORD-778899", "Set-Cookie: cart=; Max-Age=0; Path=/"], body: { mimeType: "application/json", size: 74, text: '{"order":{"orderId":"ORD-778899","total":59.95},"message":"Thank you, anna"}' } },
      timings: { total: 120.4, send: 0.4, wait: 110.2, receive: 9.8 } }],
    ["r5e9", { version: 1, id: "r5e9", source: "shop.har", request: { method: "GET", url: "http://localhost:8080/api/old", headers: [], body: null }, response: { status: 200, headers: [], body: { mimeType: "image/png", size: 20480, binary: true } } }],
  ]);
  const previewStatus = (buffers: Record<string, string>): RecordedStatus => {
    const used = [...files].filter(([path]) => /\.ts$/.test(path)).flatMap(([path, text]) => requestIds(buffers[path] ?? text));
    return { dir: "preview.recorded", stored: [...store.keys()].map((id) => [id, id === "p3c6" ? 913 : id === "c7d2" ? 1204 : 20811]), orphaned: [...store.keys()].filter((id) => !used.includes(id)), missing: [...new Set(used)].filter((id) => !store.has(id)), shared: [...new Set(used.filter((id, i) => used.indexOf(id) !== i))], planErrors: false };
  };
  /** An import writes a project at `out` (its `breaktest.config.ts`) with the flow module
   *  `flows/<id>.ts`, as the desktop app does; here a stand-in, unless something is there. */
  const standIn = (out: string, name = "Recording") => {
    if (!files.has(out)) {
      const id = flowIdFor(name);
      const project = importedProject(name, id);
      files.set(out, project.config);
      files.set(`${out.replace(/[^/]*$/, "")}${projectFlowFile(id)}`, project.flow);
    }
    return out;
  };
  return {
    // The engine's check as far as the preview knows it: which of its flows drive a browser.
    configurationCheck: async () => ({ browser: PREVIEW_BROWSER_USE }),
    ...(BROWSER_SUPPORT ? mockBrowserSupport(BROWSER_SUPPORT) : {}),
    ...(UPDATE ? mockUpdate(UPDATE) : {}),
    // A stand-in for the engine's pattern check: it knows only the malformed cases of the table
    // that bt-plan's url_pattern.rs is tested with.
    browserPatternCheck: async (patterns) => patterns.map((pattern) => {
      const known = urlPatternCases.malformed.find((c) => c.pattern === pattern);
      return known ? `\`${pattern}\` is not a pattern bt check accepts (${known.says}). The browser preview checks only the cases of bt check's own tests.` : null;
    }),
    editResult: async () => { throw new Error("Open a project to edit saved runs"); },
    resultSummary: async () => "",
    resultAnnotations: async () => ({}),
    resultLibrary: async () => PREVIEW,
    importResults: async () => {throw new Error("Open Studio to import a result");},
    exportResults: async () => {throw new Error("Open Studio to export a result");},
    exportResult: async () => {throw new Error("Open Studio to export a result");},
    openReport: async () => {},
    exportReport: async () => {throw new Error("Open Studio to export a report");},
    recoverRun: async () => { throw Error("No stored preview run"); },
    runRecord: async () => { throw Error("No stored preview run"); },
    attachRun: async () => null,
    followRun: async () => { throw Error("Open Studio to follow a running test"); },
    history: async () => [],
    runLog: async () => ({lines:[],next:null}),
    runDetail: async () => { throw Error("No stored preview run"); },
    historicalScatter: async () => NO_RAW_SAMPLES,
    historicalChart: async () => ({ticks:[],start:0,width:1}),
    errorRange: async () => {},
    historicalErrors: async () => [],
    historicalScreenshot: async () => null,
    historicalWindow: async () => [],
    scatter: async () => {},
    chooseDataFile: async () => ({ name: "customers.csv", text: "email,firstName\ncarla@example.com,Carla\n" }),
    initialPath: async () => PREVIEW_CONFIG,
    pickPlan: async () => PREVIEW_CONFIG,
    pickProject: async () => PREVIEW,
    pickFolder: async () => PREVIEW,
    createProject: async (parent, name) => {
      const folder = `${parent}/${name}`;
      const manifest = `${folder}/breaktest.config.ts`;
      if ([...files.keys()].some(path => path === folder || path.startsWith(folder + "/"))) throw new Error(`${folder} already exists. Choose a different name or location.`);
      files.set(manifest, newTypeScriptProject(name));
      files.set(`${folder}/AGENTS.md`, starterAgents);
      files.set(`${folder}/flows/main.ts`, starterFlow);
      return manifest;
    },
    pickHar: async () => "recording.har",
    pickK6: async () => { throw new Error("Open Studio on your desktop to import a local k6 script."); },
    k6Import: async () => { throw new Error("k6 conversion requires desktop Studio."); },
    pickPlaywright: async () => { throw new Error("Open Studio on your desktop to import a local Playwright test."); },
    playwrightImport: async () => { throw new Error("Playwright conversion requires desktop Studio."); },
    pickJmx: async () => "shop.jmx",
    pickNeoLoad: async () => "shop-neoload.zip",
    neoLoadResultsPreview: async () => ({ available: 3, skipped: 0 }),
    pickOpenApi: async () => { throw new Error("Open Studio on your desktop to import a local OpenAPI document."); },
    openapiImport: async () => { throw new Error("OpenAPI import requires desktop Studio."); },
    jmxImport: async (_source, manifest) => {
      const path = manifest ?? "shop-plan/breaktest.config.ts";
      let module: string | undefined;
      if (manifest) {
        const config = files.get(manifest)!;
        let n = 1;
        const folder = manifest.replace(/[^/]*$/, "");
        while (files.has(`${folder}flows/jmx-shop-${n}.ts`)) n++;
        module = `${folder}flows/jmx-shop-${n}.ts`;
        files.set(module, 'import { flow } from "breaktest";\nexport default flow({ name: "JMX Shop" }, async vu => { await vu.get("/products"); });\n');
        files.set(manifest, `import jmxShop${n} from "./flows/jmx-shop-${n}";\n` + config.replace(/tests:\s*\{/, `tests: { jmxShop${n}: { duration: "1m", flows: [{ flow: jmxShop${n}, loops: 1 }] },`));
      } else if (!files.has(path)) files.set(path, newSingleFileProject("Shop"));
      return { path, module, summary: "3 requests in 2 flows; 1 to review, 1 script", report: { requests: 3, flows: 2, review: [
      { path: "Test Plan / Browse / Products", element: "ResponseAssertion", reason: "checks on `response_message` are not converted" },
      { path: "Test Plan / Purchase / Pay / Sign", element: "JSR223PreProcessor", reason: "the script is not translated: the original is in scripts/sign-1a2b3c4d.groovy, and a TODO(bt import) comment marks where it ran" },
    ], unsupported: [{ path: "Test Plan / Browse / Socket", element: "OpenWebSocketSampler", reason: "outside what the engine does (HTTP only)" }], scripts: [{ file: "scripts/sign-1a2b3c4d.groovy", language: "groovy", lines: 12, uses: 1, status: "untranslated", element: "JSR223PreProcessor", name: "Sign" }], manual: [
      { path: "Purchase / Pay / request \"Pay\"", element: "JSR223PreProcessor", status: "todo", reason: "translate the JSR223 pre-processor \"Sign\" (groovy, 12 lines) from scripts/sign-1a2b3c4d.groovy; it ran before this request in JMeter" },
      { path: "Browse", element: "HTTPSamplerProxy", status: "leftOut", reason: "HTTPSamplerProxy \"Old page\", disabled" },
    ] } }; },
    // The preview has no agent CLI: translating is not offered.
    agents: async () => [],
    translateScript: async () => { throw new Error("Translating scripts needs the desktop app"); },
    // A stand-in list per CLI, so the chat's model choice can be tried in the browser.
    chatModels: async (agent) => agent === "codex" ? { models: [{ id: "gpt-preview", label: "GPT Preview" }, { id: "gpt-preview-mini", label: "GPT Preview Mini" }], default: "gpt-preview", status: "cache", efforts: ["low", "medium", "high", "xhigh"] }
      : agent === "claude" ? { models: [{ id: "fable" }, { id: "opus" }, { id: "sonnet" }], status: "configured" }
      : agent === "antigravity" || agent === "copilot" ? { models: [], status: "none" }
      : { models: [{ id: "provider/preview-model" }], status: "loaded" },
    pickSavePlan: async (suggested) => suggested,
    pickSavePack: async (suggested) => suggested,
    exportPack: async (_plan, out, includeData, includeResults) => ({ output: out, files: ["breaktest.resolved.json", "breaktest.config.ts", "breaktest.config.ts.map", ...(includeData ? ["data/customers.csv"] : [])], total_size: 48_213, archive_size: 9_877, sha256: "0".repeat(64), warnings: [], ...(includeData ? {} : { external: ["data/customers.csv"] }), ...(includeResults ? { results: { runs: 0, leftOut: [] } } : {}) }),
    // The stand-in keeps its files in memory: the copy is the project's files under the new
    // folder, with the unsaved text in place.
    saveAsTarget: async (plan, location, name) => {
      const from = plan.replace(/\/[^/]*$/, ""), typed = name.trim();
      if (!typed) throw new Error("Enter a name for the project's folder");
      if (typed === "." || typed === ".." || /[\\/:]/.test(typed)) throw new Error(`\`${typed}\` is not a folder name: use a name without \`/\`, \`\\\`, \`:\` or \`..\``);
      const folder = location ? `${location}/${typed}` : typed;
      if (folder === from) throw new Error(`${folder} is the folder the project is in; choose another name or location`);
      if (folder.startsWith(from + "/")) throw new Error(`${folder} is inside the project's own folder; choose a location outside it`);
      if ([...files.keys()].some((path) => path.startsWith(folder + "/"))) throw new Error(`${folder} already exists and is not empty; choose another name or location`);
      return folder;
    },
    saveAs: async (plan, folder, buffers, _includeResults, onProgress) => {
      const from = plan.replace(/\/[^/]*$/, "");
      if ([...files.keys()].some((path) => path.startsWith(folder + "/"))) throw new Error(`${folder} already exists and is not empty; choose another name or location`);
      const copied = [...files].filter(([path]) => path.startsWith(from + "/")).map(([path, text]): [string, string] => [folder + path.slice(from.length), buffers[path] ?? text]);
      for (const [path, text] of Object.entries(buffers)) if (path.startsWith(from + "/") && !files.has(path)) copied.push([folder + path.slice(from.length), text]);
      const bytes = copied.reduce((sum, [, text]) => sum + text.length, 0);
      onProgress?.(0, bytes);
      for (const [path, text] of copied) files.set(path, text);
      onProgress?.(bytes, bytes);
      return { config: folder + plan.slice(from.length), files: copied.length, bytes, runs: 0, runsLeftOut: [], notes: [] };
    },
    pickPack: async () => { throw new Error("Open Studio on your desktop to open a packed project."); },
    packUnpackTarget: async (path) => ({ folder: path.replace(/\.btz$/i, ""), inUse: false }),
    packUnpack: async () => { throw new Error("Unpacking a packed project requires desktop Studio."); },
    packImport: async () => { throw new Error("Importing a packed project requires desktop Studio."); },
    harAnalyze: async () => ({ origins: ["shop.example.com", "api.example.com", "cdn.example.net"].map((host): [string, string] => [host, `https://${host}`]), requests: 42, hosts: [["shop.example.com", 31], ["api.example.com", 8], ["cdn.example.net", 3]], uploads: ["photo.png"], explicitTransactions: false }),
    harImport: async (path, out, options) => ({ path: standIn(out, path.replace(/^.*[\\/]/, "").replace(/\.har$/i, "")), requests: 39, transactions: 4, notes: ["3 request(s) were answered from the browser cache or never sent, and are left out", ...previewThinkNotes(options)] }),
    harCorrelations: async (_path, options) => [
      { id: "aspnet-viewstate@3:1", rule: "aspnet-viewstate", group: "ASP.NET", name: "ASP.NET ViewState", variable: "aspnet_viewstate", value: "/wEPDwUKMTY3NzE5MjIzOWRk", source: 3, sourceLabel: "GET /login.aspx", targets: [4], targetLabels: ["POST /login.aspx"], generic: false, enabled: true, extract: { regex: "(?i)<input…" } },
      { id: "oauth-access-token@7:1", rule: "oauth-access-token", group: "OAuth", name: "OAuth access token", variable: "oauth_access_token", value: "eyJhbGciOiJIUzI1NiJ9.e30.sig", source: 7, sourceLabel: "POST /oauth/token", targets: [8, 9, 12], targetLabels: ["GET /api/cart", "GET /api/orders", "POST /api/orders"], generic: false, enabled: true, extract: { jsonpath: "$.access_token" } },
      ...(options.correlation?.ruleFiles.length ? [{ id: "shop-cart@9:1", rule: "shop-cart", group: "Custom", name: "Cart id", variable: "cart_id", value: "C-12345678", source: 9, sourceLabel: "GET /api/cart", targets: [12], targetLabels: ["POST /api/orders"], generic: false, enabled: true, extract: { regex: "x-cart: (\\w+)", from: "headers" } }] : []),
      { id: "generic-JSON:$.order.orderId@12", rule: "generic", group: "Generic", name: "JSON `orderId`", variable: "orderId", value: "ORD-778899", source: 12, sourceLabel: "POST /api/orders", targets: [13], targetLabels: ["GET /api/orders/ORD-778899"], generic: true, enabled: false, extract: { jsonpath: "$.order.orderId" } },
    ],
    pickRules: async () => "my-rules.json",
    recordedRead: async (_plan, id) => { const found = store.get(id); if (!found) throw new Error(`cannot read preview.recorded/${id}.json: no such file`); return found; },
    recordedStatus: async (_plan, buffers) => previewStatus(buffers),
    recordedClean: async (_plan, buffers, only) => { const orphaned = previewStatus(buffers).orphaned.filter(id => !only || only.includes(id)); orphaned.forEach((id) => store.delete(id)); return orphaned; },
    harImportProject: async (_path, manifest, flow, options) => ({ path: `${manifest.replace(/[^/]*$/, "")}${projectFlowFile(flow)}`, flow, requests: 39, transactions: 4, notes: [...previewThinkNotes(options), `added as flow \`${flow}\``] }),
    ruleFiles: async () => [],
    rulesLoad: async (project) => ({ builtin: { groups: [{ name: "OAuth", rules: [{ id: "oauth-access-token", name: "OAuth access token", variableName: "oauth_access_token", extractorType: "JSON_PATH", responseField: "BODY", expression: "$.access_token" }] }, { name: "ASP.NET", rules: [{ id: "aspnet-viewstate", name: "ASP.NET ViewState", variableName: "aspnet_viewstate", extractorType: "REGEX", responseField: "BODY", expression: "name=\"__VIEWSTATE\" value=\"([^\"]+)\"", template: "$1$" }] }] }, user: { path: "~/.bt/correlation-rules.json", data: previewRules }, project: project ? { path: `${project}/correlation-rules.json`, data: null } : null }),
    rulesSave: async (scope, project, data) => { if (scope === "user") previewRules = data; return scope === "user" ? "~/.bt/correlation-rules.json" : `${project}/correlation-rules.json`; },
    rulesTest: async (rule, sample) => { const r = rule as { expression: string }; try { return [...sample.matchAll(new RegExp(r.expression.replace(/^\(\?i\)/, ""), "g"))].map((m) => m[1] ?? m[0]).slice(0, 5); } catch (error) { throw String(error); } },
    recordInterfaces: async () => [],
    recordStart: async (listenAddress, port) => {
      recorderUpdates = [
        { kind: "start", id: 0, method: "GET", url: "https://example.com/" },
        { kind: "finish", id: 0, status: 200, body_bytes: 16 },
      ];
      return { address: `${listenAddress}:${port}`, caPath: "~/.bt/recorder-ca/breaktest-preview.cer" };
    },
    recordMark: async (name) => { recorderUpdates.push({ kind: "transaction", name }); },
    recordRequestDetail: async () => ({ revision: 1, requestHeaders: [{ name: "host", value: "example.com" }], requestBody: { text: "" }, responseHeaders: [{ name: "content-type", value: "text/plain" }], responseBody: { text: "Preview response" }, streamed: false }),
    recordStatus: async (cursor) => recorderUpdates.slice(cursor),
    recordStop: async () => "recording.har",
    validationHar: async () => { throw new Error("Saving a validation as an HTTP flow needs the desktop app: the browser preview has no browser validations."); },
    validationHarDiscard: async () => {},
    recordCancel: async () => {},
    curlImport: async (text, out, name) => ({ path: standIn(out, name), requests: Math.max(1, (text.match(/(^|[\s;&])curl\s/g) ?? []).length), transactions: 1, notes: [] }),
    readFile: async (path) => {
      const text = files.get(path);
      if (text === undefined) throw new Error(`${path} does not exist in the browser preview`);
      return text;
    },
    readFileHead: async (path, maxBytes) => {
      const text = files.get(path);
      if (text === undefined) throw new Error(`${path} does not exist in the browser preview`);
      return headOf(text, maxBytes);
    },
    enableEditorSupport: async () => "Open a local project in Studio to enable editor support on disk.",
    listFiles: async (folder) => previewEntries(files, folder),
    deleteFile: async (path, entry) => {
      if (entry?.directory) {
        for (const file of files.keys()) if (file.startsWith(path + "/")) files.delete(file);
      } else files.delete(path);
    },
    createFile: async (root, folder, name) => createIn(files, root, folder, name),
    renameEntry: async (root, from, name, manifest) => renameIn(files, root, from, name, manifest),
    // The preview has files only: an empty folder is not there.
    pruneFolder: async () => {},
    confirm: confirmInApp,
    save: async (path, text, expected) => {
      if (expected !== undefined && files.get(path) !== expected) throw new Error(path + ": file changed on disk");
      files.set(path, text);
    },
    start: async (_path, _test, validate, _onError, _thinkTime = false, _flow = null, _parallel = false, _options, _headed = false, _viewport = null, filmstrip = false) => {
      clearInterval(timer);
      stopStream?.();
      stopStream = undefined; pauseStream = undefined;
      if (validate && STREAM > 0) {
        const stream = streamValidation((event) => onEvent(event), (code) => onExit(code), { requests: STREAM, stopOnError: _onError === "stop", thinkTime: _thinkTime, browser: BROWSER_STREAM, bigMb: BIG_MB, filmstrip });
        stopStream = stream.stop; pauseStream = stream.pause;
        return;
      }
      if (validate) {
        const browse = await previewSourcePaths("flows/browse.ts", files.get(`${PREVIEW}/flows/browse.ts`)!);
        const checkout = await previewSourcePaths("flows/checkout.ts", files.get(`${PREVIEW}/flows/checkout.ts`)!);
        const epoch = Date.now();
        const places = [browse[0] ?? null, browse[1] ?? null, checkout[0] ?? null];
        onEvent({ type: "flow", name: "Browse" });
        names.forEach((name, i) => {
          if (i === 2) onEvent({ type: "flow", name: "Purchase" });
          onEvent({ type: "sample", kind: "request", startMs: [0, 1, 12][i], startEpochMs: epoch + [0, 1, 12][i], transactionId: i === 0 ? 'preview-home' : null,
            responseStats: { dnsMs: i === 0 ? 0.3 : null, connectionMs: i === 0 ? 0.5 : null, sslMs: null, source: '127.0.0.1:53000', destination: '127.0.0.1:8080', tlsVersion: null, reused: i > 0, ttfbMs: 2 + i * 3, waitMs: i === 0 ? 1.1 : 2 + i * 3, gapMs: i === 0 ? 0.1 : 0, receiveMs: 1 + i * 1.2, totalMs: 3 + i * 4.2, overheadMs: 0.2, encodedBytes: 11, decodedBytes: 11, compression: null }, name, ok: i !== 2, status: i === 2 ? 500 : 200, ms: 3 + i * 4.2, sent: 120, received: 300 + i * 80, transaction: i === 0 ? "Open homepage" : null, error: i === 2 ? "status 500" : null, url: `http://localhost:8080/api/${["home?lang=en", "cart?user=7", "checkout"][i]}`, requestHeaders: "GET /api/home HTTP/1.1\r\nhost: localhost:8080\r\naccept: application/json\r\n\r\n", requestBody: i === 2 ? '{"email":"anna@example.com"}' : null, protocol: "HTTP/1.1", responseHeaders: (i === 2 ? "HTTP/1.1 500 Internal Server Error" : "HTTP/1.1 200 OK") + "\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n", responseBody: i === 0 ? '{"user":{"name":"anna","id":7},"categories":["shoes","bags","hats"],"csrf":"t-91f2","banner":{"title":"Autumn sale","until":"2026-11-30"}}' : '{"ok":true}',
            rec: i === 0 ? "p3c6" : i === 2 ? "c7d2" : null,
            sourcePath: places[i],
            method: i === 2 ? "POST" : "GET",
            variables: [{ name: "baseUrl", value: "http://localhost:8080", changed: false }, { name: "category", value: i === 0 ? "" : "shoes", changed: i === 1 }, { name: "csrf", value: "t-91f2", changed: i === 0 }, ...(i === 2 ? [{ name: "productIds", value: "[101, 102, 103, 104]\nsecond line", changed: true }] : []), { name: "userId", value: "7", changed: i === 0 }] });
        });
        onEvent({ type: "summary", seconds: 0.1, requests: 3, errors: 1, startupMs: 2.1, rows: [] });
        onExit(1);
        return;
      }
      onEvent({type:"workloadStarted",startMs:Date.now(),durationSeconds:30});
      let second = 0, stageSecond = 0, paused = false;
      pauseStream = (hold) => {
        if (paused === hold) return;
        paused = hold;
        onEvent({ type: hold ? "paused" : "resumed" });
      };
      const totals = names.map(() => ({ count: 0, errors: 0 }));
      timer = setInterval(() => {
        second += 1;
        if (!paused) stageSecond += 1;
        const rows = names.map((name, i) => {
          const count = 40 + Math.round(Math.random() * 20);
          const errors = i === 2 && Math.random() < 0.5 ? 1 : 0;
          totals[i].count += count;
          totals[i].errors += errors;
          return { kind: "request", name, count, errors, avgMs: 8 + i * 6 + Math.random() * 6, minMs: 4 + i, maxMs: 40 + Math.random() * 60 };
        });
        // A browser flow's page metrics, named after their transaction (or page), beside a
        // custom sample of the flow's own: the preview shows their charts apart.
        const custom = (name: string, parent: string | null, ms: number) => ({ kind: "custom", name, parent, count: 2, errors: 0, avgMs: ms, minMs: ms * 0.8, maxMs: ms * 1.3 });
        rows.push(custom("Open homepage › FCP", "Open homepage", 180 + Math.random() * 40), custom("Open homepage › LCP", "Open homepage", 420 + Math.random() * 80),
          custom("Open homepage › Load", "Open homepage", 650 + Math.random() * 90), custom("Open homepage › CLS", "Open homepage", 40 + Math.random() * 30),
          custom("/checkout › FCP", null, 240 + Math.random() * 50), custom("Basket total", "Open homepage", 12 + Math.random() * 4));
        // Resources as a run with a browser bt started reports them, so the preview shows its charts.
        const users = Math.min(20, stageSecond * 2), mib = 1024 * 1024;
        const resources = { generator_cpu_percent: 6 + Math.random() * 3, generator_rss_bytes: (90 + second) * mib, controller_cpu_percent: 3 + Math.random() * 2, controller_rss_bytes: 210 * mib,
          browser_cpu_percent: users * (4 + Math.random() * 2), browser_footprint_bytes: (180 + users * 38) * mib, browser_processes: 6 + users };
        // A failed browser transaction, as the results store lists it: no times, its error whole.
        const recentErrors: RunError[] = second === 3 ? [{ type: "sample", kind: "transaction", ok: false, endMs: Date.now(), transaction: null, name: "Open homepage", ms: null as unknown as number,
          url: "http://localhost:8080/", status: 0, errorType: "Timeout", error: "Timeout 60000ms exceeded.\nCall log:\n  - waiting for locator('[data-test-id=basket]') to be visible\n", screenshotHash: null,
          startMs: 0, sent: 0, received: 0, requestHeaders: null, responseHeaders: null, responseBody: null }] : [];
        // The failed requests of the tick, each with its type, which the errors chart counts.
        const errorTypes: Record<string, number> = {};
        rows.forEach((row) => {
          if (!row.errors) return;
          const [status, errorType, error] = ([[500, "HTTP 500", "Internal Server Error"], [500, "HTTP 500", "Internal Server Error"], [0, "Transport error", "connection reset by peer"], [0, "Timeout", "operation timed out"]] as const)[second % 4];
          errorTypes[errorType] = (errorTypes[errorType] ?? 0) + row.errors;
          recentErrors.push({ type: "sample", kind: "request", ok: false, endMs: Date.now(), transaction: "Open homepage", name: row.name, ms: 30, connectMs: 2, url: "http://localhost:8080/" + row.name.toLowerCase(),
            status, errorType, error, startMs: 0, sent: 0, received: 0, requestHeaders: "GET / HTTP/1.1", responseHeaders: status ? "HTTP/1.1 500 Internal Server Error" : null, responseBody: null });
        });
        // Network bytes of the tick: from about 100 KiB/s at the start to some 120 MiB/s at 20 users, so the
        // throughput chart moves from Ki to Mi as it grows.
        const receivedBytes = Math.round((0.1 + users * users * 0.3) * mib * (0.9 + Math.random() * 0.2)), sentBytes = Math.round(receivedBytes / 300);
        onEvent({ type: "tick", seconds: second, users, requests: totals.reduce((a, t) => a + t.count, 0), errors: totals.reduce((a, t) => a + t.errors, 0), rows, resources, logicalCpus: 10, receivedBytes, sentBytes, browserResources: "measured", errorTypes, recentErrors: recentErrors.length ? recentErrors : undefined });
        if (stageSecond >= 30) {
          clearInterval(timer);
          onEvent({ type: "summary", seconds: second, requests: totals.reduce((a, t) => a + t.count, 0), errors: totals.reduce((a, t) => a + t.errors, 0), startupMs: 2.1, rows: names.map((name, i) => ({ kind: "request", name, count: totals[i].count, errors: totals[i].errors, avgMs: 10 + i * 6, minMs: 4 + i, p50Ms: 9 + i * 5, p95Ms: 22 + i * 9, p99Ms: 41 + i * 12, maxMs: 90 + i * 20, perSecond: totals[i].count / second, reasons: {} })) });
          onExit(0);
        }
      }, 1000);
    },
    stop: async () => {
      clearInterval(timer);
      stopStream?.();
      onExit(null);
    },
    pause: async (paused) => { pauseStream?.(paused); },
    onEvent: async (handler) => { onEvent = handler; return () => {}; },
    onLog: async () => () => {},
    onExit: async (handler) => { onExit = handler; return () => {}; },
  };
}

export const backend: Promise<Backend> = (inTauri ? tauriBackend() : Promise.resolve(previewBackend())).then(withTypeScript);
export const isPreview = !inTauri;

export const isDesktop = inTauri;
