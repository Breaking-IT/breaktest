// The state of the validation window, and how its two places share it.
//
// The main Studio window owns the run: it starts and stops the engine and turns what the
// engine reports into `Action`s, which `applyAction` writes into its `ValidationState`. A
// detached validation window holds a copy of that state. The main window sends it a snapshot
// when it says hello, and after that the same actions, numbered; the copy applies them with
// the same `applyAction`, and asks for a new snapshot when a number is missing. The detached
// window never talks to the engine: what the user does there goes back as a `ValidationCommand`.

import type { EngineEvent, Sample, Summary } from "./backend.ts";
import type { RequestEdit, RequestEditResult } from "./response-actions.ts";

export type ValidationOptions = {
  /** Carry on after a failed request, or stop at the first one. */
  onError: "continue" | "stop";
  /** Wait as the plan says (think steps, delays, pacing); off, a validation runs without waits. */
  thinkTime: boolean;
};
export type ValidationItem = Sample | { flow: string };
/** A line of the engine's log, in the order it came between the engine's events. */
export type LogEvent = { type: "log"; line: string };

export type ValidationState = {
  /** Counts the runs shown; 0 while there is nothing to show. */
  run: number;
  running: boolean;
  stopping: boolean;
  /** The run was started by the agent chat. */
  agent: boolean;
  phase: string;
  /** Names of the requests sent and not yet answered. */
  pending: string[];
  samples: ValidationItem[];
  logs: string[];
  summary: Summary | null;
  exitCode: number | null;
  seconds: number;
  requests: number;
  failed: number;
  options: ValidationOptions;
  planName: string;
  planPath: string | null;
  /** Something else keeps the engine busy (a load run): a validation cannot start. */
  busy: boolean;
  /** Why the last Start did nothing. */
  notice: string;
};

export type Action =
  | { type: "reset"; phase: string; agent: boolean }
  | { type: "clear" }
  | { type: "events"; events: (EngineEvent | LogEvent)[] }
  | { type: "exit"; code: number | null }
  /** A run reported whole, as the agent chat's validations are. */
  | { type: "replace"; samples: ValidationItem[]; logs: string[]; summary: Summary | null; running: boolean; phase: string; exitCode: number | null }
  | { type: "patch"; fields: Partial<Pick<ValidationState, "options" | "planName" | "planPath" | "busy" | "notice" | "stopping" | "running" | "phase">> };

export const MAX_LOG_LINES = 500;

export function emptyValidation(options: ValidationOptions = { onError: "continue", thinkTime: false }): ValidationState {
  return { run: 0, running: false, stopping: false, agent: false, phase: "", pending: [], samples: [], logs: [], summary: null, exitCode: null, seconds: 0, requests: 0, failed: 0, options, planName: "", planPath: null, busy: false, notice: "" };
}

function clearResults(state: ValidationState) {
  state.pending = []; state.samples = []; state.logs = []; state.summary = null;
  state.exitCode = null; state.seconds = 0; state.requests = 0; state.failed = 0; state.notice = "";
}

function count(state: ValidationState) {
  state.requests = 0; state.failed = 0;
  for (const item of state.samples) {
    if ("flow" in item || item.kind !== "request") continue;
    state.requests++;
    if (!item.ok) state.failed++;
  }
}

function applyEvent(state: ValidationState, event: EngineEvent | LogEvent) {
  switch (event.type) {
    case "phase": state.phase = event.message; break;
    case "requestStart": state.pending.push(event.name); break;
    case "flow": state.samples.push({ flow: event.name }); break;
    case "sample":
      state.samples.push(event);
      if (event.kind === "request") {
        state.requests++;
        if (!event.ok) state.failed++;
        const index = state.pending.indexOf(event.name);
        if (index >= 0) state.pending.splice(index, 1);
      }
      break;
    case "tick": state.seconds = event.seconds; break;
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
      state.run++; state.running = true; state.stopping = false; state.agent = action.agent; state.phase = action.phase;
      break;
    case "clear":
      clearResults(state);
      state.run = 0; state.running = false; state.stopping = false; state.agent = false; state.phase = "";
      break;
    case "events":
      for (const event of action.events) applyEvent(state, event);
      break;
    case "exit":
      state.running = false; state.stopping = false; state.exitCode = action.code; state.pending = [];
      break;
    case "replace":
      // The same run reported again keeps its number: the list keeps what was expanded.
      if (!state.agent || state.run === 0 || action.samples.length < state.samples.length) state.run++;
      state.agent = true; state.stopping = false; state.pending = []; state.notice = "";
      state.samples = action.samples; state.logs = action.logs.slice(-MAX_LOG_LINES); state.summary = action.summary;
      state.running = action.running; state.phase = action.phase; state.exitCode = action.exitCode;
      state.seconds = action.summary?.seconds ?? 0;
      count(state);
      break;
    case "patch":
      Object.assign(state, action.fields);
      break;
  }
}

// ---- Between the windows ----------------------------------------------------------------

/** From the main window to the detached one. `seq` numbers the action messages; a snapshot
 * carries the number of the last one it includes. `pick` is the place in `samples` of the
 * request that was selected where the window came from. */
export type StateMessage =
  | { kind: "snapshot"; seq: number; state: ValidationState; pick?: number }
  | { kind: "actions"; seq: number; actions: Action[] };
/** The main window's answer to an `edit` command, by the command's `id`. Not numbered: it is
 * no part of the state. */
export type ReplyMessage = { kind: "reply"; id: number; result: RequestEditResult };

/** From the detached window to the main one. */
export type ValidationCommand =
  /** The window is there (opened, or loaded again) and needs a snapshot. */
  | { type: "hello" }
  /** The window is going away. */
  | { type: "bye" }
  | { type: "start" }
  | { type: "stop" }
  | { type: "options"; options: ValidationOptions }
  /** Show the request at this place in `samples` in the editor. */
  | { type: "navigate"; index: number }
  /** Back into the main window as its floating panel. */
  | { type: "attach"; pick: number }
  /** Change a request of the plan (add a check or an extractor, show it in the editor): the
   * plan is the main window's. The answer comes back as a `ReplyMessage` with this `id`. */
  | { type: "edit"; id: number; edit: RequestEdit };

/** The main window's side: numbers what it sends. */
export class Publisher {
  seq = 0;
  /** `state` must be plain data (not a reactive proxy): it is copied between windows. */
  snapshot(state: ValidationState, pick?: number): StateMessage {
    return pick !== undefined && pick >= 0 ? { kind: "snapshot", seq: this.seq, state, pick } : { kind: "snapshot", seq: this.seq, state };
  }
  actions(actions: Action[]): StateMessage {
    return { kind: "actions", seq: ++this.seq, actions };
  }
}

/** The detached window's side: its copy, and the number of the last message in it. */
export type Replica = { state: ValidationState | null; seq: number };
export function emptyReplica(): Replica {
  return { state: null, seq: -1 };
}

/** Takes a message into the copy. `resync`: a message is missing (or there is no snapshot
 * yet), and the caller asks for a snapshot; `ignored`: the copy already has it. */
export function receive(replica: Replica, message: StateMessage): "applied" | "ignored" | "resync" {
  if (message.kind === "snapshot") {
    replica.state = message.state;
    replica.seq = message.seq;
    return "applied";
  }
  if (!replica.state) return "resync";
  if (message.seq <= replica.seq) return "ignored";
  if (message.seq !== replica.seq + 1) return "resync";
  for (const action of message.actions) applyAction(replica.state, action);
  replica.seq = message.seq;
  return "applied";
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null;

/** What came over the wire is data: only a well-formed message is taken. */
export function isStateMessage(value: unknown): value is StateMessage {
  if (!isObject(value) || !Number.isInteger(value.seq)) return false;
  if (value.kind === "snapshot") return isObject(value.state) && Array.isArray(value.state.samples) && isObject(value.state.options);
  return value.kind === "actions" && Array.isArray(value.actions) && value.actions.every((action) => isObject(action) && typeof action.type === "string");
}

export function isReplyMessage(value: unknown): value is ReplyMessage {
  return isObject(value) && value.kind === "reply" && Number.isInteger(value.id) && isObject(value.result) && typeof value.result.ok === "boolean" && typeof value.result.message === "string";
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
  return isObject(value) && (value.onError === "continue" || value.onError === "stop") && typeof value.thinkTime === "boolean";
}

export function isCommand(value: unknown): value is ValidationCommand {
  if (!isObject(value)) return false;
  switch (value.type) {
    case "hello": case "bye": case "start": case "stop": return true;
    case "options": return isOptions(value.options);
    case "navigate": return Number.isInteger(value.index) && (value.index as number) >= 0;
    case "attach": return Number.isInteger(value.pick);
    case "edit": return Number.isInteger(value.id) && isObject(value.edit) && isObject(value.edit.target);
    default: return false;
  }
}

/** The policy `bt validate --on-error` takes. */
export function onErrorPolicy(options: ValidationOptions): "stopTest" | "continue" {
  return options.onError === "stop" ? "stopTest" : "continue";
}

// ---- Kept between sessions --------------------------------------------------------------

type Store = { getItem(key: string): string | null; setItem(key: string, value: string): void };

export const OPTION_KEYS = { onError: "bt-validate-on-error", thinkTime: "bt-validate-think-time" };
/** Continue on error and no think time, unless chosen otherwise before. */
export function readOptions(store: Store): ValidationOptions {
  return { onError: store.getItem(OPTION_KEYS.onError) === "stop" ? "stop" : "continue", thinkTime: store.getItem(OPTION_KEYS.thinkTime) === "on" };
}
export function storeOptions(store: Store, options: ValidationOptions): void {
  store.setItem(OPTION_KEYS.onError, options.onError);
  store.setItem(OPTION_KEYS.thinkTime, options.thinkTime ? "on" : "off");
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
