// The state of the validation window, and how its two places share it.
//
// The main Studio window owns the run: it starts and stops the engine and turns what the
// engine reports into `Action`s, which `applyAction` writes into its `ValidationState`. A
// detached validation window holds a copy of that state, with the results as light rows. The
// main window sends it a snapshot when it says hello, and after that the same actions,
// numbered; the copy applies them with the same `applyAction`, keeps those that arrive early
// until the ones before them are there, and asks for a new snapshot only when one stays
// missing. The detached window never talks to the engine: what the user does there goes back
// as a `ValidationCommand`, and the details of a result it shows it asks the main window for.

import type { BrowserConsoleEvent, BrowserLongFrameEvent, BrowserStatsEvent, ConverterEvent, EngineEvent, Sample, Summary } from "./backend.ts";
import { bridgeSample } from "./bridge-sample.ts";
import { isStream } from "./result-timing.ts";
import { addTrailEvent, type Trail } from "./stream-trail.ts";
import { addFilmFrame, emptyFilm, type Film } from "./filmstrip.ts";

export type Diagnostic = Extract<EngineEvent, { type: "diagnostic" }>;
import type { RequestEdit, RequestEditResult } from "./response-actions.ts";
import type { PageMetric } from "./page-metrics.ts";
import { NETWORK_PRESETS, parseViewport } from "./browser-settings.ts";
import type { SearchProgress, SearchQuery } from "./validation-search.ts";

export type ValidationOptions = {
  /** Carry on after a failed request, or stop at the first one. */
  onError: "continue" | "stop";
  /** Wait as the plan says (think steps, delays, pacing); off, a validation runs without waits. */
  thinkTime: boolean;
  /** Browser flows show the browser's window (`bt validate --headed`); off, it runs headless. */
  headed: boolean;
  /** The page size of every browser flow, `WIDTHxHEIGHT` (`bt validate --viewport`), for the
   *  validation only; "" runs them as their settings say. */
  viewport: string;
  /** Browser flows capture their pages' frames for a filmstrip on the waterfall (`bt validate
   *  --filmstrip`). Missing in the options of a window from before it: off. */
  filmstrip?: boolean;
  /** The network throttling of every browser flow, a preset (`bt validate --network`), for the
   *  validation only; "" (or missing, in a window from before it) runs them as their settings say. */
  network?: string;
};
export type ValidationItem = Sample | { flow: string };
/** A line of the engine's log, in the order it came between the engine's events. */
export type LogEvent = { type: "log"; line: string };
/** A page-load mark of a browser transaction, on the clock of the samples' `startMs`: the
 * engine's `domContentLoaded` and `load`, and the `FCP` and `LCP` of its page metrics. */
export type BrowserMark = { transactionId: string; name: string; startMs: number; value?: number };

export type ValidationState = {
  /** Counts the runs shown; 0 while there is nothing to show. */
  run: number;
  running: boolean;
  stopping: boolean;
  /** The last run ended because the user stopped it. */
  stopped: boolean;
  /** The run was started by the agent chat. */
  agent: boolean;
  phase: string;
  /** Names of the requests sent and not yet answered. */
  pending: string[];
  samples: ValidationItem[];
  /** The engine's diagnostics (script errors), as it wrote them: with the flow and the
   * transaction (`transactionId`) each came out of. The last MAX_DIAGNOSTICS. */
  diagnostics: Diagnostic[];
  logs: string[];
  summary: Summary | null;
  exitCode: number | null;
  seconds: number;
  requests: number;
  /** Failed samples that fail the validation: all but the failed requests of browsers. */
  failed: number;
  /** Failed requests of browsers: shown with their status, but a browser flow fails only by
   * what it throws (a locator, `waitFor` or check that fails). */
  browserFailed: number;
  options: ValidationOptions;
  flows: {value:string;label:string}[];
  target: string;
  profiles: {value:string;label:string}[];
  profile: string;
  /** Profile override used for the displayed results, even after the selection changes. */
  runProfile: string;
  /** The target may drive a browser (validationBrowser in browser-support.ts): a browser flow
   * is among what it runs, or that is not known. Without, the browser options are not shown
   * and a validation runs without them (runOptions). */
  browser: boolean;
  planName: string;
  planPath: string | null;
  /** Something else keeps the engine busy (a load run): a validation cannot start. */
  busy: boolean;
  /** Why the last Start did nothing. */
  notice: string;
  /** The plan was edited after the run shown started: its results are of the plan before. */
  stale: boolean;
  /** The engine paused the validation (`paused`, until `resumed`). */
  paused: boolean;
  /** Where the paused flow holds, as the engine said (`held`); empty until it holds. */
  held: string;
  /** Page-load marks of browser transactions, in the order they came. */
  marks: BrowserMark[];
  /** Page metrics of browser transactions (FCP, LCP, CLS, INP, …), in the order they came. */
  metrics: PageMetric[];
  /** The browser console of browser flows, in the order it came: the last MAX_CONSOLE lines. */
  console: BrowserConsoleEvent[];
  /** What each browser transaction cost the browser (`browserStats`), by its transaction id. */
  stats: Record<string, BrowserStatsEvent>;
  /** The long animation frames of browser flows (`browserLongFrame`), in the order they came: the last MAX_LONG_FRAMES. */
  longFrames: BrowserLongFrameEvent[];
  /** The page size the run shown was started with (`--viewport`); "" for the flows' own. */
  viewport: string;
  /** The throttling preset the run shown was started with (`--network`); "" for the flows' own. */
  network?: string;
  /** What browser flows were given, where they paused and what their WebSockets and event
   * streams carried (`inputs`, `pause`, `webSocket…` and `serverSentEvent` events), for "Save as HTTP flow". A `secret` event carries the real secret: this stays in the window
   * that runs the validation. `lightState`, `lightAction` and `bridgeSamples` leave it out. */
  inputs: ConverterEvent[];
  /** The WebSocket and event stream events among `inputs`, which have a budget of their own. */
  frames: number;
  /** A converter event was not kept (a budget ran out): the validation cannot be saved as an
   * HTTP flow, as what was dropped may be a secret's value or part of the traffic. */
  inputsCut: boolean;
  /** What each WebSocket and event stream carried, by `trailKey` (the flow and the handshake's
   * request id): shown as the request's "Messages"; each message
   * stays in the window of the run, as `inputs` does. At most MAX_FRAMES messages in all (`trailed`). */
  trails: Record<string, Trail>;
  trailed: number;
  /** The characters of all the trails' messages, for their budget. */
  trailChars: number;
  /** The frames of the filmstrip (`filmstripFrame` events), within a budget (filmstrip.ts). They
   * are pixels of the pages, as a transaction's screenshot is: unlike `inputs` and `trails` they
   * carry no value the flow was given as text, and go to the detached window, which shows the
   * strip too. */
  film: Film;
};

export type Action =
  | { type: "reset"; phase: string; agent: boolean; viewport?: string; network?: string; profile?: string }
  | { type: "clear" }
  | { type: "responseDiff"; run: number; values: [number, number | null][] }
  | { type: "events"; events: (EngineEvent | LogEvent)[] }
  | { type: "exit"; code: number | null }
  /** A run reported whole, as the agent chat's validations are. */
  | { type: "replace"; samples: ValidationItem[]; diagnostics?: Diagnostic[]; console?: BrowserConsoleEvent[]; stats?: BrowserStatsEvent[]; longFrames?: BrowserLongFrameEvent[]; logs: string[]; summary: Summary | null; running: boolean; phase: string; exitCode: number | null }
  | { type: "patch"; fields: Partial<Pick<ValidationState, "options" | "flows" | "target" | "profiles" | "profile" | "browser" | "planName" | "planPath" | "busy" | "notice" | "stale" | "stopping" | "running" | "phase">> };

export const MAX_LOG_LINES = 500;
export const MAX_DIAGNOSTICS = 100;
/** The engine shows at most 200 console lines per transaction; the window keeps the last of all. */
export const MAX_CONSOLE = 2000;
/** The engine reports a long frame only when it blocked: a page that does so all the time stays within this. */
export const MAX_LONG_FRAMES = 2000;
/** A validation runs one iteration: this is far more inputs and pauses than a flow has. */
export const MAX_INPUTS = 20000;
/** WebSocket frames and closes and server-sent events kept, apart from the inputs: chatty
 * sockets and streams do not push a secret out. */
export const MAX_FRAMES = 20000;

/** Empty means keep each flow's own settings. A missing preference follows the project default. */
export function validationProfiles(outline: readonly {kind:string;label:string;detail:string}[], saved: string | null) {
  const nodes = outline.filter(n => n.kind === "profile" && n.detail !== "computed" && n.label);
  const fallback = nodes.find(n => n.detail === "default") ?? (nodes.length === 1 ? nodes[0] : undefined);
  const profiles = nodes.map(n => ({ value: n.label, label: n === fallback ? n.label + " (default)" : n.label }));
  const profile = saved !== null && (saved === "" || profiles.some(p => p.value === saved)) ? saved : fallback?.label ?? "";
  return { profiles, profile };
}

export function emptyValidation(options: ValidationOptions = { onError: "continue", thinkTime: false, headed: false, viewport: "", filmstrip: false }): ValidationState {
  return { film: emptyFilm(), viewport: "", run: 0, running: false, stopping: false, stopped: false, agent: false, phase: "", pending: [], samples: [], diagnostics: [], logs: [], summary: null, exitCode: null, seconds: 0, requests: 0, failed: 0, browserFailed: 0, options, profiles: [], profile: "", runProfile: "", flows: [], target: "all-sequential", browser: true, planName: "", planPath: null, busy: false, notice: "", stale: false, paused: false, held: "", marks: [], metrics: [], console: [], stats: {}, longFrames: [], inputs: [], frames: 0, inputsCut: false, trails: {}, trailed: 0, trailChars: 0 };
}

/** Where a paused flow holds, in words: from the engine's `held` event. */
export function heldText(event: { at?: string; name?: string | null; flowName?: string }): string {
  const name = event.name ? ` “${event.name}”` : "";
  const where = event.at === "transaction" ? `before transaction${name}` : event.at === "sleep" ? "before a sleep" : event.at === "browser" ? `before browser call${event.name ? ` ${event.name}` : ""}` : "at the next step";
  return event.flowName ? `${event.flowName}: ${where}` : where;
}

function clearResults(state: ValidationState) {
  state.pending = []; state.samples = []; state.diagnostics = []; state.logs = []; state.summary = null; state.marks = []; state.metrics = []; state.console = []; state.stats = {}; state.longFrames = []; state.inputs = []; state.frames = 0; state.inputsCut = false; state.trails = {}; state.trailed = 0; state.trailChars = 0; state.film = emptyFilm(); state.paused = false; state.held = "";
  state.exitCode = null; state.seconds = 0; state.requests = 0; state.failed = 0; state.browserFailed = 0; state.notice = ""; state.stale = false;
}

/** A request the user's browser sent: it fails only itself, not its transaction or the run. */
export function browserRequest(sample: Pick<Sample, "kind" | "resourceType">): boolean {
  return sample.kind === "request" && sample.resourceType != null;
}

function countFailed(state: ValidationState, sample: Sample) {
  if (sample.kind === "transaction" || sample.ok) return;
  if (browserRequest(sample)) state.browserFailed++;
  else state.failed++;
}

function count(state: ValidationState) {
  state.requests = 0; state.failed = 0; state.browserFailed = 0;
  for (const item of state.samples) {
    if ("flow" in item || item.kind === "transaction") continue;
    if (item.kind === "request") state.requests++;
    countFailed(state, item);
  }
}

/** A page metric's sample: a value of its transaction, not a row of its waterfall. FCP and LCP
 * are also marks on its time axis, at the navigation's start plus the time. */
function addMetric(state: ValidationState, sample: Sample) {
  const shown = sample.pageMetric!;
  const start = shown.navigationStartMs;
  // The sample is named after its context (`Log in › LCP`); the metric is its own field.
  const metric: PageMetric = { transactionId: sample.transactionId ?? null, name: shown.metric ?? sample.name, value: shown.value, unit: shown.unit, startMs: start ?? sample.startMs ?? 0, url: shown.url ?? null, element: shown.element ?? null };
  state.metrics.push(metric);
  if (metric.unit === "ms" && (metric.name === "FCP" || metric.name === "LCP") && metric.transactionId && start != null)
    state.marks.push({ transactionId: metric.transactionId, name: metric.name, startMs: start + metric.value, value: metric.value });
}

function applyEvent(state: ValidationState, event: EngineEvent | LogEvent) {
  switch (event.type) {
    case "phase": state.phase = event.message; break;
    case "requestStart": state.pending.push(event.name); break;
    case "flow": state.samples.push({ flow: event.name }); break;
    case "sample":
      if (event.pageMetric) { addMetric(state, event); break; }
      state.samples.push(event);
      countFailed(state, event);
      if (event.kind === "request") {
        state.requests++;
        const index = state.pending.indexOf(event.name);
        if (index >= 0) state.pending.splice(index, 1);
      }
      break;
    case "diagnostic":
      state.diagnostics.push(event);
      if (state.diagnostics.length > MAX_DIAGNOSTICS) state.diagnostics.splice(0, state.diagnostics.length - MAX_DIAGNOSTICS);
      break;
    case "tick": state.seconds = event.seconds; break;
    case "paused": state.paused = true; state.held = ""; break;
    case "resumed": state.paused = false; state.held = ""; break;
    case "held": if (state.paused) state.held = heldText(event); break;
    case "browserMark": state.marks.push({ transactionId: event.transactionId, name: event.name, startMs: event.startMs }); break;
    case "browserConsole":
      state.console.push(event);
      if (state.console.length > MAX_CONSOLE) state.console.splice(0, state.console.length - MAX_CONSOLE);
      break;
    case "browserStats": state.stats[event.transactionId] = event; break;
    case "browserLongFrame":
      state.longFrames.push(event);
      if (state.longFrames.length > MAX_LONG_FRAMES) state.longFrames.splice(0, state.longFrames.length - MAX_LONG_FRAMES);
      break;
    case "inputs": case "pause":
      if (state.inputs.length - state.frames < MAX_INPUTS) state.inputs.push(event);
      else state.inputsCut = true;
      break;
    case "webSocketFrame": case "webSocketClosed": case "serverSentEvent": {
      // Shown as the request's messages, and kept whole for "Save as HTTP flow".
      const used = { chars: state.trailChars, messages: state.trailed };
      addTrailEvent(state.trails, event, used, MAX_FRAMES);
      state.trailChars = used.chars; state.trailed = used.messages;
      if (state.frames < MAX_FRAMES) { state.inputs.push(event); state.frames++; }
      else state.inputsCut = true;
      break;
    }
    case "filmstripFrame": addFilmFrame(state.film, event); break;
    case "summary": state.summary = event; state.seconds = event.seconds; break;
    case "log":
      state.logs.push(event.line);
      if (state.logs.length > MAX_LOG_LINES) state.logs.splice(0, state.logs.length - MAX_LOG_LINES);
      break;
    case "engine": break;
  }
}

/** Writes an action into the state, in place: the state may be a reactive one, of which only
 * what changed is then drawn again. Both windows apply the same actions in the same order. */
export function applyAction(state: ValidationState, action: Action): void {
  switch (action.type) {
    case "reset":
      clearResults(state);
      state.run++; state.running = true; state.stopping = false; state.stopped = false; state.agent = action.agent; state.phase = action.phase; state.viewport = action.viewport ?? ""; state.network = action.network ?? ""; state.runProfile = action.profile ?? "";
      break;
    case "clear":
      clearResults(state);
      state.run = 0; state.running = false; state.stopping = false; state.stopped = false; state.agent = false; state.phase = ""; state.viewport = ""; state.network = ""; state.runProfile = "";
      break;
    case "responseDiff":
      if (action.run === state.run) for (const [index, percent] of action.values) {
        const item = state.samples[index];
        if (item && "kind" in item) item.responseDiff = percent;
      }
      break;
    case "events":
      for (const event of action.events) applyEvent(state, event);
      break;
    case "exit":
      state.running = false; state.stopped = state.stopping; state.stopping = false; state.exitCode = action.code; state.pending = []; state.paused = false; state.held = "";
      break;
    case "replace":
      // The same run reported again keeps its number: the list keeps what was expanded.
      if (!state.agent || state.run === 0 || action.samples.length < state.samples.length) { state.run++; state.stale = false; }
      state.agent = true; state.runProfile = ""; state.stopping = false; state.pending = []; state.notice = ""; state.paused = false; state.held = "";
      // The chat's results come without the flow's inputs: those of the run before are not theirs.
      state.inputs = []; state.frames = 0; state.inputsCut = false; state.trails = {}; state.trailed = 0; state.trailChars = 0; state.film = emptyFilm();
      state.metrics = []; state.marks = state.marks.filter(m => m.name !== "FCP" && m.name !== "LCP");
      state.samples = action.samples.filter(item => {
        if (!("kind" in item) || !item.pageMetric) return true;
        addMetric(state, item);
        return false;
      });
      state.diagnostics = (action.diagnostics ?? []).slice(-MAX_DIAGNOSTICS);
      state.console = (action.console ?? []).slice(-MAX_CONSOLE);
      state.stats = {}; for (const stats of action.stats ?? []) state.stats[stats.transactionId] = stats;
      state.longFrames = (action.longFrames ?? []).slice(-MAX_LONG_FRAMES);
      state.logs = action.logs.slice(-MAX_LOG_LINES); state.summary = action.summary;
      state.running = action.running; state.phase = action.phase; state.exitCode = action.exitCode;
      state.seconds = action.summary?.seconds ?? 0;
      count(state);
      break;
    case "patch":
      Object.assign(state, action.fields);
      break;
  }
}

// ---- What the window says beside its buttons ---------------------------------------------

/** How the run shown went: empty while there is nothing to show. */
export function statusText(run: ValidationState): string {
  if (run.run === 0) return "";
  const browser = run.browserFailed ? ` · ${run.browserFailed} failed in the browser` : "";
  const counts = `${run.requests} ${run.requests === 1 ? "request" : "requests"}${run.failed ? ` · ${run.failed} failed` : ""}${browser}`;
  if (run.running) return `${run.stopping ? "Stopping" : run.paused ? "Paused" : run.agent ? "Validating from chat" : "Running"} · ${counts}`;
  return `${run.failed ? "Failed" : run.stopped ? "Stopped" : run.exitCode === 0 ? "Passed" : "Ended"} · ${counts}`;
}

/** Whether the results shown are of a plan that was edited since: `startedAt` and `now` count
 * the plan's edits, at the start of the run shown and now. */
export function planChangedSince(state: { run: number }, startedAt: number, now: number): boolean {
  return state.run > 0 && now !== startedAt;
}
export const STALE_HINT = "Plan changed since this run";

/** Why Start did nothing while the plan has errors; empty once it has none. */
export function errorsNotice(errors: number): string {
  return errors > 0 ? `Fix ${errors} error${errors > 1 ? "s" : ""} first` : "";
}

// ---- The selected request ----------------------------------------------------------------

/** The selected request while the window moves or is hidden: its place in `samples`, and the
 * run it is a request of. */
export type PickRef = { run: number; index: number };
export const NO_PICK: PickRef = { run: 0, index: -1 };

/** The place in `samples` a pick names, or -1: a pick of another run, past the end or on a
 * flow's line names nothing. */
export function pickIn(state: { run: number; samples: ValidationItem[] }, pick: PickRef): number {
  if (pick.run !== state.run || state.run === 0 || !Number.isInteger(pick.index) || pick.index < 0 || pick.index >= state.samples.length) return -1;
  return "flow" in state.samples[pick.index] ? -1 : pick.index;
}

/** The pick after an action: a new run, or none, has nothing selected. */
export function pickAfter(pick: PickRef, action: Action, runBefore: number, runAfter: number): PickRef {
  return action.type === "reset" || action.type === "clear" || runBefore !== runAfter ? NO_PICK : pick;
}

/** What a result view selects when it has a place to restore (`initial`, -1 for none): only
 * while nothing is selected, and only a result that is there. -1: leave the selection. */
export function restoredPick(initial: number, current: number, samples: ValidationItem[]): number {
  if (current >= 0 || initial < 0 || initial >= samples.length || "flow" in samples[initial]) return -1;
  return initial;
}

// ---- Between the windows ----------------------------------------------------------------
//
// What crosses is light: a result goes as the row the list draws (name, outcome, timing), not
// with its headers, bodies and variables. Those stay with the main window, which hands out one
// result's details when the detached window asks for them (`details`).

/** A result as the list and its waterfall need it. Typed as a `Sample`, of which it has only
 * these fields: what shows a request's details takes them from the main window. */
export type LightSample = Sample & { light: true };
export const isLight = (sample: Sample): sample is LightSample => (sample as { light?: unknown }).light === true;

const round = (value: number) => Math.round(value * 1000) / 1000;

/** The Pause/Resume button of a running validation: what it says and sends. Only a run of
 * the window's own engine (not the chat's) can be paused, and not while it stops. */
export function pauseControl(state: Pick<ValidationState, "running" | "stopping" | "agent" | "paused">): { label: "Pause" | "Resume"; command: ViewCommand; disabled: boolean } | null {
  if (!state.running || state.agent) return null;
  return state.paused ? { label: "Resume", command: { type: "resume" }, disabled: state.stopping } : { label: "Pause", command: { type: "pause" }, disabled: state.stopping };
}
/** The timing phases the waterfall draws; those that took no time are left out. */
const TIMING = ["priorMs", "dnsMs", "connectionMs", "sslMs", "gapMs", "waitMs", "receiveMs"] as const;

/** Match by connection because subscriptions can share a URL and reuse a socket ID. */
export function sseOpening(samples: ValidationItem[], source?: number) {
  if (source == null) return null;
  const index = samples.findIndex(item => !("flow" in item) && item.sseOpening === source);
  const row = samples[index];
  return row && !("flow" in row) ? { index, row } : null;
}

export function lightSample(sample: Sample): LightSample {
  if (isLight(sample)) return sample;
  const row: Record<string, unknown> = { type: "sample", light: true, kind: sample.kind, name: sample.name, ok: sample.ok, status: sample.status, ms: round(sample.ms) };
  if (sample.flowId != null) { row.flowId=sample.flowId; row.flowName=sample.flowName; }
  if (sample.sseOpening != null) row.sseOpening = sample.sseOpening;
  if (sample.responseDiff !== undefined) row.responseDiff = sample.responseDiff;
  if (sample.startMs != null) row.startMs = round(sample.startMs);
  if (sample.transactionStartMs != null) row.transactionStartMs = round(sample.transactionStartMs);
  if (sample.transactionId != null) row.transactionId = sample.transactionId;
  if (sample.transaction != null) row.transaction = sample.transaction;
  // What the list marks on a row: a browser request's type, a transaction's screenshot (its
  // image comes with the details).
  if (sample.resourceType) row.resourceType = sample.resourceType;
  if (isStream(sample)) row.stream = true;
  // The size column: bytes received, and the decoded body for its tooltip.
  row.received = sample.received;
  if (sample.aborted) row.aborted = true;
  if (sample.screenshot) row.shot = true;
  // Counts per pattern of what was blocked or ignored: small, and the heading shows them.
  if (sample.filtered?.length) row.filtered = sample.filtered;
  // A page metric is no row: the detached window keeps it as its own copy does.
  if (sample.pageMetric) row.pageMetric = sample.pageMetric;
  const stats = sample.responseStats;
  if (stats) {
    const timing: Record<string, number> = {};
    for (const key of TIMING) { const value = stats[key]; if (value) timing[key] = round(value); }
    // Without its own number the wait is worked out from the time to the first byte.
    if (stats.waitMs == null && stats.ttfbMs) timing.ttfbMs = round(stats.ttfbMs);
    if (stats.decodedBytes != null) timing.decodedBytes = stats.decodedBytes;
    row.responseStats = timing;
  }
  return row as unknown as LightSample;
}

/** The results the chat bridge gets: the last 100 and every failure before them (up to 100), in
 * run order, so that its run_status can say why a validation failed. Image bytes (a response's
 * image, a transaction's screenshot) are left out. Only results go, never `inputs`. */
export function bridgeSamples(all: ValidationItem[], run: number): ValidationItem[] {
  return bridgeIndices(all).map((index) => {
    const sample = all[index];
    if ("flow" in sample) return sample;
    // Bodies cut and image and upload bytes left out, as `bridgeSample` says; a screenshot too.
    const light = bridgeSample(sample);
    if (!light.screenshot?.base64) return light;
    const { base64: _, ...shot } = light.screenshot;
    return { ...light, screenshot: { ...shot, run, sampleIndex: index } };
  });
}
/** Where in `all` each result the chat bridge gets is (see `bridgeSamples`): the chat names a
 * result by its place in that list. */
export function bridgeIndices(all: ValidationItem[]): number[] {
  const from = Math.max(0, all.length - 100);
  const earlier: number[] = [];
  for (let i = 0; i < from; i++) {
    const sample = all[i];
    if (!("flow" in sample) && sample.ok === false) earlier.push(i);
  }
  return [...earlier.slice(-100), ...Array.from({ length: all.length - from }, (_, i) => from + i)];
}

/** Most long frames, and most transactions' page stats, the chat bridge gets. */
export const BRIDGE_LONG_FRAMES = 200;
export const BRIDGE_STATS = 300;

/** What the chat bridge gets of a validation's page stats, bounded so that the snapshot stays
 * small: the last `BRIDGE_STATS` transactions' `browserStats` with only their first page, and
 * the `BRIDGE_LONG_FRAMES` long frames with the most blocking time (in run order), each with only
 * its first (longest) script. */
export function bridgePageStats(stats: Record<string, BrowserStatsEvent>, longFrames: BrowserLongFrameEvent[]): { stats: BrowserStatsEvent[]; longFrames: BrowserLongFrameEvent[] } {
  const kept = Object.values(stats).slice(-BRIDGE_STATS).map((event) => ({ ...event, pages: event.pages.slice(0, 1) }));
  const worst = longFrames
    .map((frame, index) => ({ frame, index }))
    .sort((a, b) => b.frame.blockingMs - a.frame.blockingMs || a.index - b.index)
    .slice(0, BRIDGE_LONG_FRAMES)
    .sort((a, b) => a.index - b.index)
    .map(({ frame }) => (frame.scripts && frame.scripts.length > 1 ? { ...frame, scripts: frame.scripts.slice(0, 1) } : frame));
  return { stats: kept, longFrames: worst };
}

const lightItem = (item: ValidationItem): ValidationItem => ("flow" in item ? { flow: item.flow } : lightSample(item));
/** Plain data of what may be a reactive object. */
const plain = <T>(value: T): T => JSON.parse(JSON.stringify(value));

/** The state as it crosses: plain data, its results as light rows. `state` may be reactive. */
export function lightState(state: ValidationState): ValidationState {
  const { samples, inputs: _secrets, trails: _trails, ...rest } = state;
  return { ...plain(rest), inputs: [], trails: {}, trailed: 0, trailChars: 0, samples: samples.map(lightItem) };
}

/** Whether the event is one kept for "Save as HTTP flow" only. */
export function converterEvent(event: { type: string }): event is ConverterEvent {
  return event.type === "inputs" || event.type === "pause" || event.type === "webSocketFrame" || event.type === "webSocketClosed" || event.type === "serverSentEvent";
}

/** An action as it crosses: plain data, its results as light rows. */
export function lightAction(action: Action): Action {
  switch (action.type) {
    // `inputs` events may carry secrets, and the other converter events belong with them: none
    // crosses (the messages of sockets, which may carry one too, stay in the window of the run).
    case "events": return { type: "events", events: action.events.filter((event) => !converterEvent(event)).map((event) => (event.type === "sample" ? lightSample(event) : plain(event))) };
    case "replace": return { ...plain({ ...action, samples: [] }), samples: action.samples.map(lightItem) };
    default: return plain(action);
  }
}

/** From the main window to the detached one. `session` is the main window's number for this
 * opening of the detached window; `seq` numbers the action messages, and a snapshot carries
 * the number of the last one it includes. `pick` is the place in `samples` of the request
 * that was selected where the window came from. */
export type StateMessage =
  | { kind: "snapshot"; session: number; seq: number; state: ValidationState; pick?: number }
  | { kind: "actions"; session: number; seq: number; actions: Action[] };
type ActionsMessage = Extract<StateMessage, { kind: "actions" }>;
/** The main window's answer to an `edit` command, by the command's `id`. Not numbered: it is
 * no part of the state. */
export type ReplyMessage = { kind: "reply"; id: number; result: RequestEditResult };
/** The main window's answer to a `details` command: the whole result at that place of that
 * run, or null when there is none. */
export type DetailsMessage = { kind: "details"; run: number; index: number; sample: Sample | null };
/** The result at `index` of run `run` is to be selected (the chat's `open`). */
export type PickMessage = { kind: "pick"; run: number; index: number };
/** What the search `id` of the detached window has found so far. */
export type SearchMessage = { kind: "search"; id: number; progress: SearchProgress };

/** What the validation view itself asks for, in the panel and in the detached window. */
export type ViewCommand =
  | { type: "target"; value: string }
  | { type: "profile"; value: string }
  | { type: "start" }
  | { type: "stop" }
  /** Hold a running validation at its next step, and go on (`bt validate --control`). */
  | { type: "pause" }
  | { type: "resume" }
  | { type: "options"; options: ValidationOptions }
  /** Show the request at this place in `samples` in the editor. */
  | { type: "navigate"; index: number }
  | { type: "samplerRewrite"; run: number; index: number; pattern: string; replacement: string }
  | { type: "allowBrowserError"; list: "console" | "samples"; run: number; index: number; match: "url" | "status" | "domain" | "path" }
  /** Add the request's domain, or its path, to the `browser.block` list its flow validates with. */
  | { type: "blockBrowserRequest"; list: "console" | "samples"; run: number; index: number; scope: "domain" | "path" }
  /** Save the browser flow with this id ("" for samples without one) as an HTTP flow. Its inputs
   * are the main window's, so the detached window asks for it there. */
  | { type: "saveHttp"; flow: string };

/** From the detached window to the main one. */
export type ValidationCommand =
  | ViewCommand
  /** The window is there (opened, or loaded again), or lost messages: it needs a snapshot.
   * `client` names this load of the window; `have` is the number of the last message in its
   * copy, -1 without one. */
  | { type: "hello"; client: string; have: number }
  /** The window is going away. */
  | { type: "bye" }
  /** The window came to the front: the target follows the flow the user is on in the Studio
   * window (validation-preselect.ts). */
  | { type: "focus" }
  /** Back into the main window as its floating panel, with the request selected in `run`. */
  | { type: "attach"; pick: number; run: number }
  /** Change a request of the plan (add a check or an extractor, show it in the editor): the
   * plan is the main window's. The answer comes back as a `ReplyMessage` with this `id`. */
  | { type: "edit"; id: number; edit: RequestEdit }
  /** The whole result at this place of this run. The answer is a `DetailsMessage`. */
  | { type: "details"; run: number; index: number }
  /** Search the results, which are whole only in the main window; null stops search `id`.
   * The answers are `SearchMessage`s with this `id`. */
  | { type: "search"; id: number; query: SearchQuery | null };
/** A command on the wire says which session it belongs to: null before the window has one. */
export type WireCommand = ValidationCommand & { session: number | null };

/** Time, as the two ends use it: the tests bring their own. */
export type Clock = { now(): number; /** Runs `run` after `ms`; the result cancels it. */ after(ms: number, run: () => void): () => void };
export const realClock: Clock = {
  now: () => Date.now(),
  after: (ms, run) => { const timer = setTimeout(run, ms); return () => clearTimeout(timer); },
};

/** The main window's side: numbers what it sends. */
export class Publisher {
  seq = 0;
  /** `state` must be what `lightState` gives: it is copied between windows. */
  snapshot(session: number, state: ValidationState, pick = -1): StateMessage {
    return pick >= 0 ? { kind: "snapshot", session, seq: this.seq, state, pick } : { kind: "snapshot", session, seq: this.seq, state };
  }
  actions(session: number, actions: Action[]): StateMessage {
    return { kind: "actions", session, seq: ++this.seq, actions: actions.map(lightAction) };
  }
}

/** The main window's sessions: one for each time it opens the detached window. What comes
 * from a window of another session, or after the session was closed, is not taken. */
export class Host {
  /** The session that is open, or null. */
  session: number | null = null;
  private next: number;
  /** Numbers start at the time, so that a main window loaded again does not reuse one. */
  constructor(first: number = Date.now()) { this.next = first; }
  /** Opens a session (the one that is open stays). */
  open(): number {
    return (this.session ??= this.next++);
  }
  close(): void { this.session = null; }
  /** What to do with a command from the wire. `take`: it is of the open session. `join`: no
   * session is open and a window that has none asks for one, which only a main window that
   * does not open the window itself allows (`mayJoin`: the browser preview, where the second
   * tab is opened by hand). `ignore`: of an old session, or of a window that was closed. */
  admit(command: WireCommand, mayJoin = false): "take" | "join" | "ignore" {
    if (this.session === null) return mayJoin && command.type === "hello" && command.session === null ? "join" : "ignore";
    // A hello may come from a window that has no session yet, or (a main window loaded
    // again) an older one: the snapshot it gets tells it the session.
    if (command.type === "hello") return "take";
    return command.session === this.session ? "take" : "ignore";
  }
}

/** Sends the main window's snapshots: one at a time, never two within `interval`, however
 * many windows ask and however often. A window that asks again for the snapshot that is on
 * its way to it is not sent another. */
export class SnapshotGate {
  /** Snapshots sent: for the tests and for measuring. */
  sent = 0;
  private busy = false;
  private queued = false;
  private cancel: (() => void) | null = null;
  private last = -Infinity;
  private asker = "";
  private sentTo = "";
  private sentSeq = -1;
  private send: () => { seq: number; done?: Promise<unknown> | void };
  private clock: Clock;
  private interval: number;
  private grace: number;
  /** `send` sends a snapshot and says its number, and when it has left (`done`). */
  constructor(send: () => { seq: number; done?: Promise<unknown> | void }, clock: Clock = realClock, interval = 1000, grace = 2500) {
    this.send = send; this.clock = clock; this.interval = interval; this.grace = grace;
  }
  /** A window asks for a snapshot: `client` and `have` as in its `hello`. */
  request(client: string, have: number): void {
    // What it lacks is in the snapshot sent to it a moment ago, which it does not have yet.
    if (client === this.sentTo && have < this.sentSeq && (this.busy || this.clock.now() - this.last < this.grace)) return;
    this.asker = client;
    if (this.busy) { this.queued = true; return; }
    if (this.cancel) return;
    this.schedule();
  }
  /** Forgets what was asked for and sent: the session ended. */
  reset(): void {
    this.cancel?.(); this.cancel = null; this.queued = false; this.sentTo = ""; this.sentSeq = -1;
  }
  private schedule() {
    const wait = this.last + this.interval - this.clock.now();
    if (wait <= 0) this.fire();
    else this.cancel = this.clock.after(wait, () => { this.cancel = null; this.fire(); });
  }
  private fire() {
    this.busy = true; this.queued = false; this.last = this.clock.now(); this.sentTo = this.asker;
    const finish = () => { this.busy = false; if (this.queued && !this.cancel) { this.queued = false; this.schedule(); } };
    let done: Promise<unknown> | void;
    try {
      const sending = this.send();
      this.sentSeq = sending.seq; this.sent++;
      done = sending.done;
    } catch { finish(); return; }
    if (done) void done.then(finish, finish); else finish();
  }
}

/** The detached window's copy: the state, the number of the last message in it, and the main
 * window's session it is a copy of. */
export type Replica = { state: ValidationState | null; seq: number; session: number | null };
export function emptyReplica(): Replica {
  return { state: null, seq: -1, session: null };
}

export const FOLLOW = {
  /** After the first `hello` without an answer; doubles up to `maxAsk`. */
  firstAsk: 1000,
  maxAsk: 8000,
  /** How long a missing message may be late before a snapshot is asked for. */
  gapWait: 300,
  /** Messages kept while one before them is missing. */
  maxBuffered: 256,
};

/** The detached window's side. It says `hello` until it has a snapshot; messages that arrive
 * ahead of what it has (before the snapshot, or out of order) wait, and are applied once the
 * one before them is there. Only a message that stays missing makes it ask again, and then
 * less and less often. */
export class Follower {
  /** Names this load of the window in its `hello`s. */
  readonly client: string;
  /** How often it said `hello`: for the tests and for measuring. */
  hellos = 0;
  private replica: Replica;
  private post: (command: WireCommand) => void;
  private clock: Clock;
  private buffer = new Map<number, ActionsMessage>();
  private cancel: (() => void) | null = null;
  private delay = FOLLOW.firstAsk;
  private stopped = false;
  /** `replica` is written in place (it may be a reactive object). */
  constructor(replica: Replica, post: (command: WireCommand) => void, clock: Clock = realClock, client: string = Math.random().toString(36).slice(2)) {
    this.replica = replica; this.post = post; this.clock = clock; this.client = client;
  }
  /** Asks for the first snapshot, again (less and less often) until it comes. */
  start(): void {
    if (!this.stopped && !this.cancel) this.ask();
  }
  /** The window goes away or back into the main window: nothing is asked for or taken any more. */
  stop(): void {
    this.stopped = true; this.cancel?.(); this.cancel = null; this.buffer.clear();
  }
  get ended(): boolean { return this.stopped; }
  /** Sends a command, as one of this window's session. */
  send(command: ValidationCommand): void {
    if (!this.stopped) this.post({ ...command, session: this.replica.session });
  }
  /** Messages that wait for one before them. */
  get waiting(): number { return this.buffer.size; }

  /** Takes a message from the main window. `buffered`: it waits for what comes before it. */
  take(message: StateMessage): "applied" | "ignored" | "buffered" {
    if (this.stopped) return "ignored";
    const replica = this.replica;
    if (replica.session !== null && message.session < replica.session) return "ignored";
    if (message.kind === "snapshot") {
      // Older than the copy (the actions after it overtook it): taking it would lose what
      // they brought.
      if (replica.state && message.session === replica.session && message.seq <= replica.seq) return "ignored";
      replica.state = message.state; replica.seq = message.seq; replica.session = message.session;
      for (const [seq, waiting] of this.buffer) if (waiting.session !== message.session || seq <= message.seq) this.buffer.delete(seq);
      this.drain();
      this.cancel?.(); this.cancel = null;
      // Still a message missing: it may yet come; if not, ask again, later than last time.
      if (this.needs()) this.wait(this.delay); else this.delay = FOLLOW.firstAsk;
      return "applied";
    }
    if (replica.state && message.session === replica.session) {
      if (message.seq <= replica.seq) return "ignored";
      if (message.seq === replica.seq + 1) {
        this.apply(message);
        this.drain();
        if (!this.needs()) { this.cancel?.(); this.cancel = null; this.delay = FOLLOW.firstAsk; }
        return "applied";
      }
    }
    this.buffer.set(message.seq, message);
    // The oldest go first: after them is a hole that only a snapshot fills.
    while (this.buffer.size > FOLLOW.maxBuffered) this.buffer.delete(Math.min(...this.buffer.keys()));
    if (!this.cancel) this.wait(FOLLOW.gapWait);
    return "buffered";
  }

  private apply(message: ActionsMessage) {
    for (const action of message.actions) applyAction(this.replica.state!, action);
    this.replica.seq = message.seq;
  }
  private drain() {
    for (let next = this.buffer.get(this.replica.seq + 1); next && next.session === this.replica.session; next = this.buffer.get(this.replica.seq + 1)) {
      this.buffer.delete(next.seq);
      this.apply(next);
    }
  }
  /** Without a snapshot, or with messages that wait for a missing one. */
  private needs(): boolean {
    return !this.replica.state || this.buffer.size > 0;
  }
  private wait(ms: number) {
    this.cancel = this.clock.after(ms, () => { this.cancel = null; if (this.needs()) this.ask(); });
  }
  private ask() {
    this.hellos++;
    this.post({ type: "hello", client: this.client, have: this.replica.state ? this.replica.seq : -1, session: this.replica.session });
    this.wait(this.delay);
    this.delay = Math.min(this.delay * 2, FOLLOW.maxAsk);
  }
}

/** The details of results the detached window got from the main window, by run and place:
 * the last ones looked at. A result that is asked for is not asked for again for a moment. */
export class DetailsCache {
  private kept = new Map<string, Sample>();
  private asked = new Map<string, number>();
  private max: number;
  private retryMs: number;
  private now: () => number;
  constructor(max = 100, retryMs = 1500, now: () => number = () => Date.now()) { this.max = max; this.retryMs = retryMs; this.now = now; }
  /** The details of the result that `row` is the light row of, when they are here. Details
   * of another result (the run was reported anew) are not. */
  get(run: number, index: number, row: Sample): Sample | undefined {
    const key = `${run}:${index}`;
    const found = this.kept.get(key);
    if (!found) return undefined;
    if (found.name !== row.name || found.kind !== row.kind || round(found.ms) !== round(row.ms)) { this.kept.delete(key); return undefined; }
    return found;
  }
  /** The command that asks for a result's details, or null when it was sent a moment ago. */
  ask(run: number, index: number): ValidationCommand | null {
    const key = `${run}:${index}`, now = this.now();
    const before = this.asked.get(key);
    if (before !== undefined && now - before < this.retryMs) return null;
    this.asked.set(key, now);
    return { type: "details", run, index };
  }
  /** Takes an answer; false when it brought nothing. */
  take(message: DetailsMessage): boolean {
    const key = `${message.run}:${message.index}`;
    this.asked.delete(key);
    if (!message.sample) return false;
    // Taken last: kept longest.
    this.kept.delete(key); this.kept.set(key, message.sample);
    while (this.kept.size > this.max) this.kept.delete(this.kept.keys().next().value!);
    return true;
  }
  get size(): number { return this.kept.size; }
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null;

/** What came over the wire is data: only a well-formed message is taken. */
export function isStateMessage(value: unknown): value is StateMessage {
  if (!isObject(value) || !Number.isInteger(value.seq) || !Number.isInteger(value.session)) return false;
  if (value.kind === "snapshot") return isObject(value.state) && Array.isArray(value.state.samples) && isObject(value.state.options);
  return value.kind === "actions" && Array.isArray(value.actions) && value.actions.every((action) => isObject(action) && typeof action.type === "string");
}

export function isReplyMessage(value: unknown): value is ReplyMessage {
  return isObject(value) && value.kind === "reply" && Number.isInteger(value.id) && isObject(value.result) && typeof value.result.ok === "boolean" && typeof value.result.message === "string";
}

export function isPickMessage(value: unknown): value is PickMessage {
  return isObject(value) && value.kind === "pick" && Number.isInteger(value.run) && Number.isInteger(value.index);
}

export function isSearchMessage(value: unknown): value is SearchMessage {
  return isObject(value) && value.kind === "search" && Number.isInteger(value.id) && isObject(value.progress) && Array.isArray(value.progress.matches) && typeof value.progress.done === "boolean";
}

/** The detached window's searches, run by the main window: one at a time, the answers of an
 * earlier one dropped. */
export class RemoteSearch {
  private id = 0;
  private current: ((progress: SearchProgress) => void) | null = null;
  private send: (command: ValidationCommand) => void;
  constructor(send: (command: ValidationCommand) => void) { this.send = send; }
  /** Starts a search; the result stops it. */
  start(query: SearchQuery, update: (progress: SearchProgress) => void): () => void {
    const id = ++this.id;
    this.current = update;
    this.send({ type: "search", id, query });
    return () => {
      if (this.id !== id) return;
      this.current = null;
      this.send({ type: "search", id, query: null });
    };
  }
  /** Takes an answer; one of a search that was stopped or replaced is dropped. */
  take(message: SearchMessage) {
    if (message.id === this.id) this.current?.(message.progress);
  }
}

export function isDetailsMessage(value: unknown): value is DetailsMessage {
  return isObject(value) && value.kind === "details" && Number.isInteger(value.run) && Number.isInteger(value.index) && (value.sample === null || (isObject(value.sample) && typeof value.sample.name === "string"));
}

/** The detached window's edits that wait for the main window's answer. An edit that gets no
 * answer in time fails with a message rather than waiting for ever. */
export class PendingEdits {
  private next = 1;
  private waiting = new Map<number, (result: RequestEditResult) => void>();
  private timeoutMs: number;
  constructor(timeoutMs = 15000) { this.timeoutMs = timeoutMs; }
  /** The command to send, and the answer once it comes. */
  ask(edit: RequestEdit): { command: ValidationCommand; answer: Promise<RequestEditResult> } {
    const id = this.next++;
    const answer = new Promise<RequestEditResult>((resolve) => {
      const timer = setTimeout(() => this.settle({ kind: "reply", id, result: { ok: false, message: "The Studio window did not answer." } }), this.timeoutMs);
      this.waiting.set(id, (result) => { clearTimeout(timer); resolve(result); });
    });
    return { command: { type: "edit", id, edit }, answer };
  }
  /** Takes an answer; false when nothing waits for it. */
  settle(reply: ReplyMessage): boolean {
    const resolve = this.waiting.get(reply.id);
    if (!resolve) return false;
    this.waiting.delete(reply.id);
    resolve(reply.result);
    return true;
  }
}

export function isOptions(value: unknown): value is ValidationOptions {
  return isObject(value) && (value.onError === "continue" || value.onError === "stop") && typeof value.thinkTime === "boolean" && typeof value.headed === "boolean"
    && (value.filmstrip === undefined || typeof value.filmstrip === "boolean")
    && (value.viewport === undefined || value.viewport === "" || (typeof value.viewport === "string" && parseViewport(value.viewport) !== null))
    && (value.network === undefined || value.network === "" || (typeof value.network === "string" && networkArgument({ network: value.network }) !== null));
}

/** A well-formed command from the wire: one that says its session. */
export function isCommand(value: unknown): value is WireCommand {
  if (!isObject(value) || !(value.session === null || Number.isInteger(value.session))) return false;
  const place = (at: unknown) => Number.isInteger(at) && (at as number) >= 0;
  switch (value.type) {
    case "bye": case "focus": case "start": case "stop": case "pause": case "resume": return true;
    case "hello": return typeof value.client === "string" && Number.isInteger(value.have);
    case "profile": case "target": return typeof value.value === "string";
    case "options": return isOptions(value.options);
    case "navigate": return place(value.index);
    case "samplerRewrite": return place(value.index) && place(value.run) && typeof value.pattern === "string" && !!value.pattern && typeof value.replacement === "string" && !!value.replacement.trim();
    case "allowBrowserError": return (value.list === "samples" || value.list === "console") && place(value.index) && place(value.run) && ["url", "status", "domain", "path"].includes(value.match as string);
    case "blockBrowserRequest": return (value.list === "samples" || value.list === "console") && place(value.index) && place(value.run) && (value.scope === "domain" || value.scope === "path");
    case "saveHttp": return typeof value.flow === "string";
    case "attach": return Number.isInteger(value.pick) && Number.isInteger(value.run);
    case "edit": return Number.isInteger(value.id) && isObject(value.edit) && isObject(value.edit.target);
    case "details": return Number.isInteger(value.run) && place(value.index);
    case "search": return Number.isInteger(value.id) && (value.query === null || (isObject(value.query) && typeof value.query.text === "string" && typeof value.query.caseSensitive === "boolean"));
    default: return false;
  }
}

/** The policy `bt validate --on-error` takes. */
export function onErrorPolicy(options: ValidationOptions): ValidationOptions["onError"] {
  return options.onError;
}

// ---- Kept between sessions --------------------------------------------------------------

type Store = { getItem(key: string): string | null; setItem(key: string, value: string): void };

export const OPTION_KEYS = { onError: "bt-validate-on-error", thinkTime: "bt-validate-think-time", headed: "bt-validate-headed", viewport: "bt-validate-viewport", filmstrip: "bt-validate-filmstrip", network: "bt-validate-network" };
/** Continue on error, no think time, a headless browser, the flows' own page size and network, and no filmstrip, unless chosen otherwise before. */
export function readOptions(store: Store): ValidationOptions {
  const size = parseViewport(store.getItem(OPTION_KEYS.viewport) ?? "");
  return { onError: store.getItem(OPTION_KEYS.onError) === "stop" ? "stop" : "continue", thinkTime: store.getItem(OPTION_KEYS.thinkTime) === "on", headed: store.getItem(OPTION_KEYS.headed) === "on", viewport: size ? `${size.width}x${size.height}` : "", filmstrip: store.getItem(OPTION_KEYS.filmstrip) === "on", network: networkArgument({ network: store.getItem(OPTION_KEYS.network) ?? "" }) ?? "" };
}
/** The options a validation runs with: those chosen, or, when no flow it runs drives a browser,
 * none of the browser ones (no `--headed`, `--viewport`, `--network` or `--filmstrip`). What is chosen stays
 * for the next validation of a browser flow. */
export function runOptions(options: ValidationOptions, browser: boolean): ValidationOptions {
  return browser ? options : { ...options, headed: false, viewport: "", filmstrip: false, network: "" };
}
/** The `--network` of a validation with these options: `none` or a preset, else null for the
 * flows' own throttling. */
export function networkArgument(options: Pick<ValidationOptions, "network">): string | null {
  const network = options.network ?? "";
  return network === "none" || NETWORK_PRESETS.some((p) => p.id === network) ? network : null;
}
/** The `--viewport` of a validation with these options, or null for the flows' own page size. */
export function viewportArgument(options: ValidationOptions): string | null {
  const size = parseViewport(options.viewport ?? "");
  return size ? `${size.width}x${size.height}` : null;
}
export function storeOptions(store: Store, options: ValidationOptions): void {
  store.setItem(OPTION_KEYS.onError, options.onError);
  store.setItem(OPTION_KEYS.thinkTime, options.thinkTime ? "on" : "off");
  store.setItem(OPTION_KEYS.headed, options.headed ? "on" : "off");
  store.setItem(OPTION_KEYS.viewport, viewportArgument(options) ?? "");
  store.setItem(OPTION_KEYS.filmstrip, options.filmstrip ? "on" : "off");
  store.setItem(OPTION_KEYS.network, networkArgument(options) ?? "");
}

/** How the window shows the results: the list beside the details or above them, and whether
 * the list follows the newest result. `split` is the list's share of the room, in percent. */
export type ViewPrefs = { layout: "side" | "stacked"; autoScroll: boolean; split: { side: number; stacked: number } };
export const VIEW_KEY = "bt-validation-view";
export const SPLIT_RANGE = { min: 20, max: 80 };
export const clampSplit = (value: number) => Math.max(SPLIT_RANGE.min, Math.min(SPLIT_RANGE.max, value));
export function readView(store: Store): ViewPrefs {
  const prefs: ViewPrefs = { layout: "side", autoScroll: true, split: { side: 52, stacked: 45 } };
  try {
    const saved = JSON.parse(store.getItem(VIEW_KEY) ?? "null");
    if (isObject(saved)) {
      if (saved.layout === "stacked") prefs.layout = "stacked";
      if (saved.autoScroll === false) prefs.autoScroll = false;
      if (isObject(saved.split)) {
        if (Number.isFinite(saved.split.side)) prefs.split.side = clampSplit(saved.split.side as number);
        if (Number.isFinite(saved.split.stacked)) prefs.split.stacked = clampSplit(saved.split.stacked as number);
      }
    }
  } catch { /* A damaged preference is the default. */ }
  return prefs;
}
export function storeView(store: Store, prefs: ViewPrefs): void {
  store.setItem(VIEW_KEY, JSON.stringify(prefs));
}

/** The title of the detached window. */
export function windowTitle(planName: string): string {
  return planName.trim() ? `Validation — ${planName.trim()}` : "Validation";
}
