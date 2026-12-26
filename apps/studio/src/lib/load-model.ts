// The test screen's edits of a flow entry's load (closed and open model, stages, per-user
// limits, pacing) and the load-over-time series its chart draws. Edits return a new form model
// (form-value.ts) that changes only what they edit; defaults are left out of the file.
import { addIn, deleteIn, getIn, isObject, setIn, type Json } from "./form-value.ts";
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

/** A number as Rust's `f64::from_str` reads it (finite values only). */
const FLOAT = /^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/;
/** The units of a rate the engine knows (`bt_plan::duration::parse_rate`). */
const RATE_UNITS: Record<string, number> = { s: 1, sec: 1, m: 60, min: 60, h: 3600 };

/** New users per second of an open-model rate, read exactly as the engine reads it
 * (`Rate::per_second`): a number that is not negative, `0` with any unit, or a count above
 * zero per `s`, `sec`, `m`, `min` or `h`, such as `6/min`. Null when the engine rejects it. */
export function parseRate(value: unknown): number | null {
  if (value === undefined || value === null || value === "") return null;
  if (typeof value === "number") return Number.isFinite(value) && value >= 0 ? value : null;
  const text = String(value);
  const slash = text.indexOf("/");
  const count = (slash < 0 ? text : text.slice(0, slash)).trim();
  if (FLOAT.test(count) && Number(count) === 0) return 0;
  const whole = text.trim();
  if (FLOAT.test(whole)) { const n = Number(whole); return n >= 0 && Number.isFinite(n) ? n : null; }
  if (slash < 0 || !FLOAT.test(count)) return null;
  const n = Number(count), per = RATE_UNITS[text.slice(slash + 1).trim()];
  return Number.isFinite(n) && n > 0 && per ? n / per : null;
}

const plain = (data: Json, path: Path): any => getIn(data, path);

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

const closedOnly = ["newUserEachIteration", "loops", "duration", "pacing"];
const openOnly = ["arrivals"];

/** Switches a flow entry between the closed and the open model. Closed is the default and is
 * not written. Settings of the other model go, and the stages start again from a first stage
 * of the new model. */
export function setModel(data: Json, entry: Path, model: Model): Json {
  const current = modelOf(plain(data, entry));
  if (current === model) return data;
  let next = data;
  for (const key of model === "open" ? closedOnly : openOnly) next = deleteIn(next, [...entry, key]);
  if (model === "open") {
    next = placeKey(next, entry, "stages", [{ rate: 1 }]);
    next = placeKey(next, entry, "model", "open");
  } else {
    next = deleteIn(next, [...entry, "model"]);
    next = deleteIn(next, [...entry, "stages"]);
  }
  return next;
}

/** The settings written in a flow entry that switching it to `model` would take out: the
 * other model's keys and its stages, leaving out values that only say the default (the
 * closed default stage `{users: 1}`, the open first stage `{rate: 1}`, `arrivals: even`). The
 * test screen asks before it discards any. */
export function modelSwitchLoses(entry: any, model: Model): string[] {
  if (!entry || modelOf(entry) === model) return [];
  const set = (key: string) => entry[key] !== undefined && entry[key] !== null;
  const lost = (model === "open" ? closedOnly : openOnly).filter((key) => set(key) && !(key === "arrivals" && entry[key] === "even"));
  const stages = Array.isArray(entry.stages) ? entry.stages : [];
  const only = (stage: any, key: string, value: unknown) => stage && typeof stage === "object" && Object.keys(stage).length === 1 && Number(stage[key]) === value;
  const defaultStages = !stages.length || (stages.length === 1 && (model === "open" ? only(stages[0], "users", 1) : only(stages[0], "rate", 1)));
  if (!defaultStages) lost.push("stages");
  return lost;
}

const LOST_NAMES: Record<string, string> = { loops: "loops", duration: "user duration", pacing: "pacing", stages: "stages", arrivals: "arrivals" };

/** The question the test screen asks before switching an entry to `model` takes out
 * `lost` (modelSwitchLoses). */
export function modelSwitchQuestion(model: Model, lost: string[]): { title: string; message: string; confirm: string } {
  const names = lost.map((key) => LOST_NAMES[key] ?? key).join(", ").replace(/, ([^,]*)$/, " and $1");
  return {
    title: `Switch to the ${model} model?`,
    message: `This removes the ${names} of this flow entry.`,
    confirm: `Switch to ${model}`,
  };
}

/** The profile a test's entries run with when they name none: the test's, else the default
 * profile. Null when neither is known. */
export function testProfileOf(test: any, defaultProfile: string | null): string | null {
  return typeof test?.profile === "string" && test.profile ? test.profile : defaultProfile;
}

/** Whether the test screen offers a flow entry its own profile: in a test of two or more
 * entries, or when the entry names one already. One entry runs with the test's profile. */
export function showsEntryProfile(entries: readonly unknown[], entry: any): boolean {
  return entries.length >= 2 || (typeof entry?.profile === "string" && entry.profile !== "");
}

/** The choices of a flow entry's profile: first the test's (written as no `profile`), then the
 * project's profiles, and a profile the entry names that the project lacks, marked missing. */
export function entryProfileOptions(entry: any, testProfile: string | null, profiles: readonly string[]): { value: string; label: string }[] {
  const own = typeof entry?.profile === "string" ? entry.profile : "";
  return [
    { value: "", label: testProfile ? `Test profile (${testProfile})` : "Test profile" },
    ...profiles.map((id) => ({ value: id, label: id })),
    ...(own && !profiles.includes(own) ? [{ value: own, label: `${own} (missing)` }] : []),
  ];
}

/** Writes the stages an entry runs without having them in the file yet: the closed default
 * of one user. */
function materialize(data: Json, entry: Path): Json {
  const stages = getIn(data, [...entry, "stages"]);
  if (Array.isArray(stages) && stages.length) return data;
  return placeKey(data, entry, "stages", [modelOf(plain(data, entry)) === "open" ? { rate: 1 } : { users: 1 }]);
}

/** Appends a stage: closed, twice the users of the last one (10 after one user) over a minute;
 * open, a ramp to twice the last rate over a minute. */
export function addStage(data: Json, entry: Path): Json {
  const next = materialize(data, entry);
  const stages = plain(next, [...entry, "stages"]) as any[];
  const last = stages.at(-1) ?? {};
  let stage: Record<string, unknown>;
  if (modelOf(plain(next, entry)) === "open") {
    const rate = parseRate(last.rampTo ?? last.rate) ?? 1;
    stage = { rampTo: rate ? rate * 2 : 1, ramp: "1m" };
  } else {
    const users = Number(last.users ?? 1);
    stage = { users: users > 1 ? users * 2 : 10, ramp: "1m" };
  }
  return Array.isArray(getIn(next, [...entry, "stages"])) ? addIn(next, [...entry, "stages"], stage) : next;
}

/** Takes a stage out. A closed entry whose last stage goes runs the default one user again;
 * an open entry keeps at least one stage. */
export function removeStage(data: Json, entry: Path, index: number): Json {
  const list = getIn(data, [...entry, "stages"]);
  if (!Array.isArray(list) || index < 0 || index >= list.length) return data;
  if (list.length === 1 && modelOf(plain(data, entry)) === "open") throw new Error("An open entry needs a stage.");
  const next = deleteIn(data, [...entry, "stages", index]);
  return list.length === 1 ? deleteIn(next, [...entry, "stages"]) : next;
}

/** Sets one field of a stage from what was typed: `users` a whole number, a rate a number or
 * text with a unit, a time a duration. Empty takes the field out. */
export function setStageField(data: Json, entry: Path, index: number, key: "users" | "rate" | "rampTo" | "ramp" | "hold", raw: string): Json {
  let next = materialize(data, entry);
  const path = [...entry, "stages", index];
  const value = raw.trim();
  if (!value) {
    next = deleteIn(next, [...path, key]);
    const stages = getIn(next, [...entry, "stages"]);
    // The closed default stage cleared again: back to no stages at all.
    if (Array.isArray(stages) && stages.length === 1 && modelOf(plain(next, entry)) === "closed" && Object.keys(plain(next, path) ?? {}).length === 0) next = deleteIn(next, [...entry, "stages"]);
    return next;
  }
  if (key === "users") {
    if (!/^\d+$/.test(value)) throw new Error("Enter a whole number of users.");
    return setIn(next, [...path, key], Number(value));
  } else if (key === "rate" || key === "rampTo") {
    if (parseRate(value) === null) throw new Error("Enter new users per second, for example 2, or a count per s, sec, m, min or h, for example 6/min.");
    return setIn(next, [...path, key], /^\d+(\.\d+)?$/.test(value) ? Number(value) : value);
  } else {
    if (parseDuration(value) === null) throw new Error("Enter a time, for example 30s, 1m or 1m30s.");
    return setIn(next, [...path, key], value);
  }
}

export type Limit = "none" | "loops" | "duration" | "both";
/** How long a closed-model user stays: no limit (the default), a number of loops, a time of
 * its own, or both (whichever comes first). */
export function limitOf(entry: any): Limit {
  const loops = entry?.loops !== undefined && entry?.loops !== null, duration = entry?.duration !== undefined && entry?.duration !== null;
  return loops && duration ? "both" : loops ? "loops" : duration ? "duration" : "none";
}
export function setLimit(data: Json, entry: Path, limit: Limit): Json {
  const current = plain(data, entry) ?? {};
  let next = data;
  if (limit === "none" || limit === "duration") next = deleteIn(next, [...entry, "loops"]);
  if (limit === "none" || limit === "loops") next = deleteIn(next, [...entry, "duration"]);
  if ((limit === "loops" || limit === "both") && current.loops == null) next = placeKey(next, entry, "loops", 1);
  if ((limit === "duration" || limit === "both") && current.duration == null) next = placeKey(next, entry, "duration", "5m");
  return next;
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
export function setPacing(data: Json, entry: Path, mode: PacingMode, min?: string, max?: string): Json {
  const current = pacingOf(plain(data, entry));
  const low = (min ?? current.min).trim() || "10s";
  const high = (max ?? current.max).trim() || (mode === "fixed" ? "" : formatDuration((parseDuration(low) ?? 10) * 2));
  for (const value of [low, high]) if (value && parseDuration(value) === null) throw new Error("Enter a time, for example 10s or 1m.");
  if (mode === "none") return deleteIn(data, [...entry, "pacing"]);
  if (mode === "fixed") return placeKey(data, entry, "pacing", low);
  return placeKey(data, entry, "pacing", mode === "gaussian" ? { min: low, max: high, distribution: "gaussian" } : { min: low, max: high });
}

/** Adds a flow entry that runs `flow` with one user; `flows` is created when missing. A flow
 * the test already runs gets a `name` of its own, as results tell entries apart by name:
 * `Browse 2` after `Browse`. */
export function addEntry(data: Json, test: Path, flow: string, flowName: string = flow): { data: Json; index: number } {
  const list = getIn(data, [...test, "flows"]);
  const entries: any[] = Array.isArray(list) ? list : [];
  const names = new Set(entries.map((e) => String(e?.name ?? (e?.flow === flow ? flowName : e?.flow))));
  let name: string | undefined;
  if (names.has(flowName)) { let n = 2; while (names.has(`${flowName} ${n}`)) n++; name = `${flowName} ${n}`; }
  const value = name ? { flow, name } : { flow };
  if (Array.isArray(list)) return { data: addIn(data, [...test, "flows"], value), index: list.length };
  return { data: placeKey(data, test, "flows", [value]), index: 0 };
}

/** Sets a top-level key of a test (or anything) from text; empty takes it out. */
export function setValue(data: Json, path: Path, value: unknown): Json {
  if (value === undefined || value === null || value === "") return deleteIn(data, path);
  return placeKey(data, path.slice(0, -1), String(path.at(-1)), value);
}

// --- load over time ---------------------------------------------------------------------

export type Series = {
  name: string;
  model: Model;
  /** [seconds, value]; a step is two points at one time. */
  points: [number, number][];
  /** The last value holds until the test's duration. */
  endless: boolean;
  /** When the entry's end (or, after such an entry in a sequence, its start) is not a fixed
   * time: what it waits for. Drawn dashed. */
  note: string | null;
  /** The most the entry can still run after `points` end, when its users decide when they
   * finish (`loops`): drawn as a dashed line, not stacked. */
  tail: [number, number][];
  /** Its start is not a fixed time either: it waits for an entry before it. */
  uncertain: boolean;
};

/** `w` users (or arrivals per second) added evenly from `a` to `b`; at once when `a === b`. */
type Ramp = { a: number; b: number; w: number };

/** The points of a sum of ramps, from `start`: exact, steps included. */
function rampPoints(ramps: Ramp[], start: number): [number, number][] {
  const times = [...new Set(ramps.flatMap((r) => [r.a, r.b]).filter((t) => t >= start))].sort((x, y) => x - y);
  const valueAt = (t: number, side: "left" | "right") => ramps.reduce((sum, r) => sum + r.w * (r.a === r.b ? (side === "left" ? (t > r.a ? 1 : 0) : (t >= r.a ? 1 : 0)) : Math.min(1, Math.max(0, (t - r.a) / (r.b - r.a)))), 0);
  const points: [number, number][] = [[start, 0]];
  const add = (t: number, v: number) => { const last = points.at(-1)!; if (last[0] !== t || last[1] !== v) points.push([t, round(v)]); };
  for (const t of times) { add(t, valueAt(t, "left")); add(t, valueAt(t, "right")); }
  // Points on a straight line between their neighbours say nothing.
  return points.filter((p, i) => {
    const before = points[i - 1], after = points[i + 1];
    if (!before || !after || before[0] === p[0] || after[0] === p[0]) return true;
    return Math.abs(before[1] + (after[1] - before[1]) * (p[0] - before[0]) / (after[0] - before[0]) - p[1]) > 1e-9;
  });
}
const round = (v: number) => Math.round(v * 1e9) / 1e9;

/** The users of a closed entry, as the engine schedules them (`closed_stages` and
 * `closed_user`): a stage adds users evenly over its ramp, or takes the latest-started ones
 * away evenly over it; a user with a `duration` of its own leaves that long after its start,
 * or when its stage takes it away, whichever is first. */
function closedRamps(stages: any[], start: number, userDuration: number): { ramps: Ramp[]; stagesEnd: number; endless: boolean; end: number; users: number } {
  const ramps: Ramp[] = [];
  // Users present, in the order they started: `n` started evenly from `s0` to `s1`.
  const active: { s0: number; s1: number; n: number }[] = [];
  let at = start, count = 0, stagesEnd = start, end = start, users = 0;
  const leave = (s0: number, s1: number, n: number, y0: number, y1: number) => {
    // A user at u (0..1) of the cohort starts at s0 + (s1 - s0)u and is taken away at
    // y1 - (y1 - y0)u (the latest-started first); with a duration of its own it leaves at
    // start + duration when that is earlier. Both are straight in u, so this is at most two
    // even stretches of leaving.
    ramps.push({ a: s0, b: s1, w: n });
    let split = 1; // users before `split` leave by their own duration
    if (!Number.isFinite(userDuration)) split = 0;
    else {
      const slope = (s1 - s0) + (y1 - y0), offset = s0 + userDuration - y1;
      split = slope > 0 ? Math.min(1, Math.max(0, -offset / slope)) : offset < 0 ? 1 : 0;
    }
    if (split > 0) { ramps.push({ a: s0 + userDuration, b: s0 + (s1 - s0) * split + userDuration, w: -n * split }); end = Math.max(end, s0 + (s1 - s0) * split + userDuration); }
    if (split < 1) { ramps.push({ a: y0, b: y1 - (y1 - y0) * split, w: -n * (1 - split) }); end = Math.max(end, y1 - (y1 - y0) * split); }
  };
  for (const stage of stages) {
    const over = parseDuration(stage?.ramp) ?? 0;
    // A stage without `users` goes to 0, as in the engine.
    const to = Number.isInteger(Number(stage?.users)) && stage?.users !== null && stage?.users !== "" && Number(stage?.users) >= 0 ? Number(stage.users) : 0;
    if (to > count) { active.push({ s0: at, s1: at + over, n: to - count }); users += to - count; }
    else if (to < count) {
      const k = count - to;
      for (let done = 0; done < k; ) {
        const top = active.at(-1)!;
        const take = Math.min(top.n, k - done);
        const cut = top.s0 + (top.s1 - top.s0) * (top.n - take) / top.n;
        leave(cut, top.s1, take, at + over * done / k, at + over * (done + take) / k);
        top.s1 = cut; top.n -= take; done += take;
        if (!top.n) active.pop();
      }
    }
    count = to;
    stagesEnd = at + over;
    at += over + (parseDuration(stage?.hold) ?? 0);
  }
  for (const cohort of active) leave(cohort.s0, cohort.s1, cohort.n, Infinity, Infinity);
  return { ramps: ramps.filter((r) => Number.isFinite(r.a) && Number.isFinite(r.b)), stagesEnd, endless: count > 0 && !Number.isFinite(userDuration), end, users };
}

/** The arrival rate of an open entry, as `RateSchedule::stages` builds it: a stage goes from
 * `rate` (default: where the one before ended) to `rampTo` over `ramp`, then stays for `hold`;
 * the last stage's `hold` changes nothing. A last rate above 0 goes on until the test ends;
 * a last rate of 0 ends the entry where the last ramp ends. */
function openPoints(stages: any[], start: number): { points: [number, number][]; end: number; last: number } {
  const points: [number, number][] = [[start, 0]];
  let t = start, value = 0;
  stages.forEach((stage, index) => {
    const from = parseRate(stage?.rate) ?? value, to = parseRate(stage?.rampTo) ?? from;
    if (from !== value) points.push([t, from]);
    t += parseDuration(stage?.ramp) ?? 0; value = to;
    points.push([t, to]);
    const hold = index + 1 < stages.length ? parseDuration(stage?.hold) ?? 0 : 0;
    if (hold) { t += hold; points.push([t, to]); }
  });
  if (value === 0 && points.at(-1)![1] !== 0) points.push([t, 0]);
  return { points: points.filter((p, i) => i === 0 || p[0] !== points[i - 1][0] || p[1] !== points[i - 1][1]), end: t, last: value };
}

/** The users (closed) or new users per second (open) of each flow entry over time, as the
 * engine runs them: stages one after the other, the last one holding until
 * the test's duration unless it ends on 0. With `order: sequence` an entry starts when the
 * one before it has ended. An entry whose users stop after `loops` ends when they finish: it
 * is drawn up to the end of its stages, with the most it can still run as a dashed tail, and
 * the entries after it in a sequence are marked as starting when it finishes. Points are
 * [seconds, value]; a step is two points at one time. */
export function loadSeries(test: any, flowName: (id: string) => string = (id) => id): { duration: number; series: Series[] } {
  const duration = parseDuration(test?.duration) ?? 0;
  const entries: any[] = Array.isArray(test?.flows) ? test.flows : [];
  const sequence = test?.order === "sequence";
  let previousEnd = 0;
  let waitsFor: string | null = null;
  const series = entries.map((entry, index): Series => {
    const model = modelOf(entry);
    const name = String(entry?.name ?? flowName(String(entry?.flow ?? "")) ?? "") || `Entry ${index + 1}`;
    const start = sequence && index > 0 ? previousEnd : 0;
    const uncertain = sequence && waitsFor !== null;
    const before = uncertain ? `starts when ${waitsFor}'s users finish` : null;
    const { stages, written } = stagesOf(entry);
    let points: [number, number][], tail: [number, number][] = [], endless: boolean, end: number, note = before;
    let hasTasks = true;
    if (model === "open") {
      const open = openPoints(written ? stages : [], start);
      points = open.points; endless = open.last > 0; end = open.end;
      if (endless && duration > end) {
        if (entry?.maxIterations != null) tail = [[end, open.last], [duration, open.last]];
        else points.push([duration, open.last]);
      }
    } else {
      const loops = entry?.loops !== undefined && entry?.loops !== null;
      const own = parseDuration(entry?.duration);
      const closed = closedRamps(written ? stages : [{ users: 1 }], start, own === null ? Infinity : own);
      hasTasks = closed.users > 0;
      points = rampPoints(closed.ramps, start);
      endless = closed.endless; end = closed.end;
      if (endless && duration > (points.at(-1)?.[0] ?? 0)) points.push([duration, points.at(-1)![1]]);
      if ((loops || entry?.maxIterations != null) && hasTasks) {
        // The users leave after their loops: nobody knows when. What is certain runs to the
        // end of the stages; after it, the most it can be.
        const cut = Math.max(start, closed.stagesEnd);
        const value = valueAt(points, cut, "right");
        tail = [[cut, value], ...points.filter(([t]) => t > cut)];
        if (tail.length === 1) tail = [];
        points = [...points.filter(([t]) => t <= cut)];
        if (points.at(-1)![0] !== cut || points.at(-1)![1] !== value) points.push([cut, value]);
        end = cut;
        note = before ? `${before}; ends when its users finish` : "ends when its users finish";
        if (sequence) waitsFor = name;
      }
    }
    if (entry?.maxIterations != null && hasTasks) {
      note = [before, `up to ${entry.maxIterations} iterations total`].filter(Boolean).join("; ");
      if (sequence) waitsFor = name;
    }
    // In a sequence the next entry waits for this one; one without users is skipped.
    if (hasTasks) previousEnd = end;
    return { name, model, points: clip(points, duration), endless, note, tail: clip(tail, duration), uncertain };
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

/** Peak scheduled load in each unit. Runtime expressions have no static peak. */
export function plannedPeaks(test: Json | undefined) {
  if (!test || JSON.stringify(test).includes("${")) return [];
  const {series} = loadSeries(test);
  return (["closed", "open"] as const).flatMap(model => {
    const entries = series.filter(entry => entry.model === model);
    if (!entries.length) return [];
    // A concurrent entry may still be running when another reaches its
    // peak. In a sequence the next entry waits until this one has finished.
    const possible = isObject(test) && test.order === "sequence" ? entries : entries.map(entry =>
      entry.tail.length ? {...entry, points: [...entry.points, ...entry.tail.slice(1)]} : entry);
    const top = stack(possible).at(-1)!.top;
    return [{model, peak:top.reduce((max, [,value]) => Math.max(max, value), 0)}];
  });
}
