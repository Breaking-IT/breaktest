// The test screen's edits of a flow entry's load (closed and open model, stages, per-user
// limits, pacing) and the load-over-time series its chart draws. Edits go through the YAML
// document so comments and layout elsewhere stay; defaults are left out of the file.
import { isSeq, parseDocument, type Document } from "yaml";
import { placeKey } from "./key-order.ts";

export type Path = (string | number)[];
export type Model = "closed" | "open";

/** Seconds of a plan duration (`500ms`, `10s`, `1m30s`), or null when it is not one. */
export function parseDuration(value: unknown): number | null {
  if (value === undefined || value === null) return null;
  const text = String(value).trim();
  if (text === "0") return 0;
  if (!text) return null;
  let total = 0, rest = text;
  while (rest) {
    const match = /^(\d+(?:\.\d+)?)\s*(ms|s|min|m|h)/.exec(rest);
    if (!match) return null;
    const n = Number(match[1]);
    total += match[2] === "ms" ? n / 1000 : match[2] === "s" ? n : match[2] === "h" ? n * 3600 : n * 60;
    rest = rest.slice(match[0].length);
  }
  return total;
}

/** Short text for a number of seconds, as plans write it: `90` is `1m30s`. */
export function formatDuration(seconds: number): string {
  if (seconds <= 0) return "0s";
  if (seconds < 1) return `${Math.round(seconds * 1000)}ms`;
  let rest = Math.round(seconds), out = "";
  for (const [unit, size] of [["h", 3600], ["m", 60], ["s", 1]] as const) {
    if (rest >= size) { out += `${Math.floor(rest / size)}${unit}`; rest %= size; }
  }
  return out;
}

/** New users per second of an open-model rate: a number, or text such as `6/min`. */
export function parseRate(value: unknown): number | null {
  if (value === undefined || value === null || value === "") return null;
  if (typeof value === "number") return Number.isFinite(value) && value >= 0 ? value : null;
  const text = String(value).trim();
  if (/^\d+(\.\d+)?$/.test(text)) return Number(text);
  const match = /^(\d+(?:\.\d+)?)\s*\/\s*(.+)$/.exec(text);
  if (!match) return null;
  const unit = match[2].trim();
  const per = ({ s: 1, sec: 1, second: 1, m: 60, min: 60, minute: 60, h: 3600, hour: 3600 } as Record<string, number>)[unit] ?? parseDuration(unit);
  return per ? Number(match[1]) / per : null;
}

function load(text: string): Document {
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before editing the test.");
  return doc;
}
const out = (doc: Document) => doc.toString({ lineWidth: 0, flowCollectionPadding: false });
const plain = (doc: Document, path: Path): any => {
  const found = doc.getIn(path, true) as any;
  return found && typeof found === "object" && "toJSON" in found ? found.toJSON() : found;
};

/** The model of a flow entry: closed unless it says `model: open`. */
export function modelOf(entry: any): Model {
  return entry?.model === "open" ? "open" : "closed";
}

/** The stages a flow entry runs, as the engine reads them: a closed entry without stages runs
 * one user. `written` says whether they are in the file. */
export function stagesOf(entry: any): { stages: any[]; written: boolean } {
  if (Array.isArray(entry?.stages) && entry.stages.length) return { stages: entry.stages, written: true };
  return { stages: modelOf(entry) === "open" ? [{}] : [{}], written: false };
}

const closedOnly = ["loops", "duration", "pacing"];
const openOnly = ["arrivals", "maxUsers"];

/** Switches a flow entry between the closed and the open model. Closed is the default and is
 * not written. Settings of the other model go, and the stages start again from a first stage
 * of the new model. */
export function setModel(text: string, entry: Path, model: Model): string {
  const doc = load(text);
  const current = modelOf(plain(doc, entry));
  if (current === model) return text;
  for (const key of model === "open" ? closedOnly : openOnly) doc.deleteIn([...entry, key]);
  if (model === "open") {
    placeKey(doc, entry, "stages", stageList(doc, { rate: 1 }));
    placeKey(doc, entry, "model", "open");
  } else {
    doc.deleteIn([...entry, "model"]);
    doc.deleteIn([...entry, "stages"]);
  }
  return out(doc);
}

/** A block list of stages, each written on one line: `- {users: 10, ramp: 1m}`. */
function stageList(doc: Document, first: Record<string, unknown>) {
  const list = doc.createNode([]) as any;
  list.add(doc.createNode(first, { flow: true }));
  return list;
}

/** Writes the stages an entry runs without having them in the file yet: the closed default
 * of one user. */
function materialize(doc: Document, entry: Path) {
  const stages = doc.getIn([...entry, "stages"], true);
  if (isSeq(stages) && stages.items.length) return;
  placeKey(doc, entry, "stages", stageList(doc, modelOf(plain(doc, entry)) === "open" ? { rate: 1 } : { users: 1 }));
}

/** Appends a stage: closed, twice the users of the last one (10 after one user) over a minute;
 * open, a ramp to twice the last rate over a minute. */
export function addStage(text: string, entry: Path): string {
  const doc = load(text);
  materialize(doc, entry);
  const stages = plain(doc, [...entry, "stages"]) as any[];
  const last = stages.at(-1) ?? {};
  let next: Record<string, unknown>;
  if (modelOf(plain(doc, entry)) === "open") {
    const rate = parseRate(last.rampTo ?? last.rate) ?? 1;
    next = { rampTo: rate ? rate * 2 : 1, ramp: "1m" };
  } else {
    const users = Number(last.users ?? 1);
    next = { users: users > 1 ? users * 2 : 10, ramp: "1m" };
  }
  const list = doc.getIn([...entry, "stages"], true);
  if (isSeq(list)) list.add(doc.createNode(next, { flow: true }));
  return out(doc);
}

/** Takes a stage out. A closed entry whose last stage goes runs the default one user again;
 * an open entry keeps at least one stage. */
export function removeStage(text: string, entry: Path, index: number): string {
  const doc = load(text);
  const list = doc.getIn([...entry, "stages"], true);
  if (!isSeq(list) || !list.items[index]) return text;
  if (list.items.length === 1 && modelOf(plain(doc, entry)) === "open") throw new Error("An open entry needs a stage.");
  list.items.splice(index, 1);
  if (!list.items.length) doc.deleteIn([...entry, "stages"]);
  return out(doc);
}

/** Sets one field of a stage from what was typed: `users` a whole number, a rate a number or
 * text with a unit, a time a duration. Empty takes the field out. */
export function setStageField(text: string, entry: Path, index: number, key: "users" | "rate" | "rampTo" | "ramp" | "hold", raw: string): string {
  const doc = load(text);
  materialize(doc, entry);
  const path = [...entry, "stages", index];
  const value = raw.trim();
  if (!value) {
    doc.deleteIn([...path, key]);
    const stages = doc.getIn([...entry, "stages"], true);
    // The closed default stage cleared again: back to no stages at all.
    if (isSeq(stages) && stages.items.length === 1 && modelOf(plain(doc, entry)) === "closed" && Object.keys(plain(doc, path) ?? {}).length === 0) doc.deleteIn([...entry, "stages"]);
    return out(doc);
  }
  if (key === "users") {
    if (!/^\d+$/.test(value)) throw new Error("Enter a whole number of users.");
    doc.setIn([...path, key], Number(value));
  } else if (key === "rate" || key === "rampTo") {
    if (parseRate(value) === null) throw new Error("Enter users per second, for example 2 or 6/min.");
    doc.setIn([...path, key], /^\d+(\.\d+)?$/.test(value) ? Number(value) : value);
  } else {
    if (parseDuration(value) === null) throw new Error("Enter a time, for example 30s, 1m or 1m30s.");
    doc.setIn([...path, key], value);
  }
  return out(doc);
}

export type Limit = "none" | "loops" | "duration" | "both";
/** How long a closed-model user stays: no limit (the default), a number of loops, a time of
 * its own, or both (whichever comes first). */
export function limitOf(entry: any): Limit {
  const loops = entry?.loops !== undefined && entry?.loops !== null, duration = entry?.duration !== undefined && entry?.duration !== null;
  return loops && duration ? "both" : loops ? "loops" : duration ? "duration" : "none";
}
export function setLimit(text: string, entry: Path, limit: Limit): string {
  const doc = load(text);
  const current = plain(doc, entry) ?? {};
  if (limit === "none" || limit === "duration") doc.deleteIn([...entry, "loops"]);
  if (limit === "none" || limit === "loops") doc.deleteIn([...entry, "duration"]);
  if ((limit === "loops" || limit === "both") && current.loops == null) placeKey(doc, entry, "loops", 1);
  if ((limit === "duration" || limit === "both") && current.duration == null) placeKey(doc, entry, "duration", "5m");
  return out(doc);
}

export type PacingMode = "none" | "fixed" | "random" | "gaussian";
/** The pacing of an entry: `15s` is fixed; `{min, max}` random unless it says otherwise. */
export function pacingOf(entry: any): { mode: PacingMode; min: string; max: string } {
  const pacing = entry?.pacing;
  if (pacing === undefined || pacing === null) return { mode: "none", min: "", max: "" };
  if (typeof pacing !== "object") return { mode: "fixed", min: String(pacing), max: "" };
  const min = pacing.min == null ? "" : String(pacing.min), max = pacing.max == null ? "" : String(pacing.max);
  const mode: PacingMode = pacing.distribution === "fixed" ? "fixed" : pacing.distribution === "gaussian" ? "gaussian" : max ? "random" : "fixed";
  return { mode, min, max };
}
/** Writes pacing in its shortest form: fixed as `pacing: 15s`, random as `{min, max}`, gaussian
 * with `distribution: gaussian`. */
export function setPacing(text: string, entry: Path, mode: PacingMode, min?: string, max?: string): string {
  const doc = load(text);
  const current = pacingOf(plain(doc, entry));
  const low = (min ?? current.min).trim() || "10s";
  const high = (max ?? current.max).trim() || (mode === "fixed" ? "" : formatDuration((parseDuration(low) ?? 10) * 2));
  for (const value of [low, high]) if (value && parseDuration(value) === null) throw new Error("Enter a time, for example 10s or 1m.");
  if (mode === "none") doc.deleteIn([...entry, "pacing"]);
  else if (mode === "fixed") placeKey(doc, entry, "pacing", low);
  else placeKey(doc, entry, "pacing", doc.createNode(mode === "gaussian" ? { min: low, max: high, distribution: "gaussian" } : { min: low, max: high }, { flow: true }));
  return out(doc);
}

/** Adds a flow entry that runs `flow` with one user; `flows` is created when missing. A flow
 * the test already runs gets a `name` of its own, as results tell entries apart by name:
 * `Browse 2` after `Browse`. */
export function addEntry(text: string, test: Path, flow: string, flowName: string = flow): { text: string; index: number } {
  const doc = load(text);
  const list = doc.getIn([...test, "flows"], true);
  const entries: any[] = isSeq(list) ? (list.toJSON() as any[]) : [];
  const names = new Set(entries.map((e) => String(e?.name ?? (e?.flow === flow ? flowName : e?.flow))));
  let name: string | undefined;
  if (names.has(flowName)) { let n = 2; while (names.has(`${flowName} ${n}`)) n++; name = `${flowName} ${n}`; }
  const value = name ? { flow, name } : { flow };
  if (isSeq(list)) {
    // An empty `flows: []` becomes a block list.
    if (!list.items.length) list.flow = false;
    list.add(doc.createNode(value, { flow: true }));
    return { text: out(doc), index: list.items.length - 1 };
  }
  const fresh = doc.createNode([]) as any;
  fresh.add(doc.createNode(value, { flow: true }));
  placeKey(doc, test, "flows", fresh);
  return { text: out(doc), index: 0 };
}

/** Sets a top-level key of a test (or anything) from text; empty takes it out. */
export function setValue(text: string, path: Path, value: unknown): string {
  const doc = load(text);
  if (value === undefined || value === null || value === "") doc.deleteIn(path);
  else placeKey(doc, path.slice(0, -1), String(path.at(-1)), value);
  return out(doc);
}

// --- load over time ---------------------------------------------------------------------

export type Series = { name: string; model: Model; points: [number, number][]; endless: boolean };

/** The users (closed) or new users per second (open) of each flow entry over time, as the
 * engine runs them: stages one after the other from `startAfter`, the last one holding until
 * the test's duration. With `order: sequence` an entry starts when the stages of the one
 * before it have ended. Points are [seconds, value]; a step is two points at one time. */
export function loadSeries(test: any, flowName: (id: string) => string = (id) => id): { duration: number; series: Series[] } {
  const duration = parseDuration(test?.duration) ?? 0;
  const entries: any[] = Array.isArray(test?.flows) ? test.flows : [];
  const sequence = test?.order === "sequence";
  let previousEnd = 0;
  const series = entries.map((entry, index) => {
    const model = modelOf(entry);
    const start = (sequence && index > 0 ? previousEnd : 0) + (parseDuration(entry?.startAfter) ?? 0);
    const points: [number, number][] = [[start, 0]];
    let t = start, value = 0;
    const { stages, written } = stagesOf(entry);
    const list = written ? stages : model === "open" ? [] : [{ users: 1 }];
    for (const stage of list) {
      const ramp = parseDuration(stage?.ramp) ?? 0, hold = parseDuration(stage?.hold) ?? 0;
      let from: number, to: number;
      if (model === "open") {
        from = parseRate(stage?.rate) ?? value;
        to = parseRate(stage?.rampTo) ?? from;
      } else {
        from = value;
        to = Number.isFinite(Number(stage?.users)) && stage?.users !== null && stage?.users !== undefined ? Number(stage.users) : value;
      }
      if (from !== value) points.push([t, from]);
      t += ramp; value = to;
      points.push([t, to]);
      if (hold) { t += hold; points.push([t, to]); }
    }
    const endless = value > 0;
    previousEnd = t;
    if (endless && duration > t) points.push([duration, value]);
    else if (!endless && points.at(-1)![1] !== 0) points.push([t, 0]);
    const name = entry?.name ?? flowName(String(entry?.flow ?? ""));
    return { name: String(name || `Entry ${index + 1}`), model, points: clip(points, duration), endless };
  });
  return { duration, series };
}

function clip(points: [number, number][], until: number): [number, number][] {
  if (!until) return points;
  const result: [number, number][] = [];
  for (let i = 0; i < points.length; i++) {
    const [t, v] = points[i];
    if (t <= until) { result.push([t, v]); continue; }
    const [pt, pv] = points[i - 1] ?? [0, 0];
    if (pt < until) result.push([until, pv + (v - pv) * (until - pt) / (t - pt)]);
    break;
  }
  return result;
}

/** The value of a series at a time, approached from the left or the right of a step. */
export function valueAt(points: [number, number][], t: number, side: "left" | "right"): number {
  if (!points.length || t < points[0][0] || t > points.at(-1)![0]) return 0;
  const at = points.map(([pt], i) => pt === t ? i : -1).filter((i) => i >= 0);
  if (at.length) return points[side === "left" ? at[0] : at.at(-1)!][1];
  for (let i = 1; i < points.length; i++) {
    const [t0, v0] = points[i - 1], [t1, v1] = points[i];
    if (t >= t0 && t <= t1) return t1 === t0 ? v1 : v0 + (v1 - v0) * (t - t0) / (t1 - t0);
  }
  return 0;
}

/** The series on top of each other: for each, the outline of its band's top edge. */
export function stack(series: Series[]): { name: string; top: [number, number][]; bottom: [number, number][] }[] {
  const times = [...new Set(series.flatMap((s) => s.points.map(([t]) => t)))].sort((a, b) => a - b);
  let below = times.map(() => [0, 0]);
  return series.map((s) => {
    const values = times.map((t) => [valueAt(s.points, t, "left"), valueAt(s.points, t, "right")]);
    const top = values.map(([l, r], i) => [below[i][0] + l, below[i][1] + r]);
    const line = (edge: number[][]) => times.flatMap((t, i): [number, number][] => edge[i][0] === edge[i][1] ? [[t, edge[i][0]]] : [[t, edge[i][0]], [t, edge[i][1]]]);
    const band = { name: s.name, top: line(top), bottom: line(below) };
    below = top;
    return band;
  });
}
