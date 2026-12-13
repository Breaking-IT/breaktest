// The browser settings of a profile (`profiles.<name>.browser`) and of a flow's overrides
// (`overrides.browser`) in their form model (typescript-forms.ts): what each control shows when
// nothing is set, where a flow's effective value comes from, the edits the controls make and
// the checks they run before writing. The settings are bt-plan's `BrowserSettings`
// (model/browser.rs); the limits are those of `bt check` (validate/http.rs).
//
// A value the form cannot represent is code: a form string with `${…}` in it (an `env(…)` call,
// a variable, a spread or a computed list, typescript-forms.ts). It is shown as set in code and
// never edited here; the edits around it leave it as it is.
import schema from "../../../../schemas/plan.schema.json" with { type: "json" };
import { deleteIn, getIn, isObject, moveIn, setIn, type Json, type Key } from "./form-value.ts";
import { durationSeconds } from "./typescript-plan.ts";

export type Path = readonly Key[];
type Defs = Record<string, { enum?: string[]; anyOf?: { items?: { enum?: string[] } }[]; oneOf?: { const?: string }[] }>;
const defs = (schema as unknown as { $defs: Defs }).$defs;

/** The page metrics, in the order results list them (bt-plan's `PAGE_METRICS`). */
export const PAGE_METRICS: readonly string[] = defs.BrowserMetrics.anyOf?.find((v) => v.items)?.items?.enum ?? [];
/** What `metrics: true`, and no setting, records: LCP and Load (bt-plan's `DEFAULT_PAGE_METRICS`). */
export const DEFAULT_METRICS: readonly string[] = ["LCP", "Load"];
/** Why INP is not in the default set, in one line. */
export const INP_REASON = "Off by default: it runs a script in every page, which costs bt CPU on each page load.";
export const COLOR_SCHEMES: readonly string[] = defs.BrowserColorScheme.enum ?? [];
export const REDUCED_MOTION: readonly string[] = defs.BrowserReducedMotion.enum ?? [];
export const SERVICE_WORKERS: readonly string[] = defs.BrowserServiceWorkers.enum ?? [];
export const SCREENSHOT_TYPES: readonly string[] = defs.BrowserScreenshotType.enum ?? [];
/** What a headless browser identifies as (bt-plan's `HeadlessIdentity`): `chrome`, `headless`. */
export const HEADLESS_IDENTITIES: readonly string[] = (defs.HeadlessIdentity.oneOf ?? []).map((v) => v.const).filter((v): v is string => !!v);
/** What a new user gets of the browser (bt-plan's `NewUserContext`): `new`, `reset`. */
export const NEW_USER_CONTEXTS: readonly string[] = (defs.NewUserContext.oneOf ?? []).map((v) => v.const).filter((v): v is string => !!v);
/** Network throttling presets (`browser.network`), Chrome DevTools' values: latency in ms and
 *  throughput in kbit/s. */
export type NetworkPreset = { id: string; label: string; latencyMs: number; downloadKbps: number; uploadKbps: number };
export const NETWORK_PRESETS: readonly NetworkPreset[] = [
  { id: "3g", label: "3G", latencyMs: 2000, downloadKbps: 400, uploadKbps: 400 },
  { id: "slow4g", label: "Slow 4G", latencyMs: 562.5, downloadKbps: 1440, uploadKbps: 675 },
  { id: "fast4g", label: "Fast 4G", latencyMs: 165, downloadKbps: 8100, uploadKbps: 1350 },
];
export const NETWORK_NOTE = "Throttling is per user: each user's pages get it. It delays responses in the browser; the server still receives the requests immediately. A flow can change it per user with vu.browserNetwork(...).";
/** A preset's numbers in one line: `2000 ms latency, 400 kbit/s down, 400 kbit/s up`. */
export const networkPresetText = (p: NetworkPreset) => `${p.latencyMs} ms latency, ${p.downloadKbps} kbit/s down, ${p.uploadKbps} kbit/s up`;
/** What a `network` value shows as in the select: "" (unset), `none`, a preset id or `custom`. */
export function networkChoice(value: unknown): string {
  if (value === undefined) return "";
  if (typeof value === "string") return value === "none" || NETWORK_PRESETS.some((p) => p.id === value) ? value : "custom";
  return "custom";
}
/** The three fields of a custom `network` as typed: latency in ms, kbit/s down and up. A preset
 *  gives its numbers to start from; unset fields are empty (unlimited). */
export function networkDrafts(value: unknown): { latency: string; down: string; up: string } {
  const preset = typeof value === "string" ? NETWORK_PRESETS.find((p) => p.id === value) : undefined;
  if (preset) return { latency: String(preset.latencyMs), down: String(preset.downloadKbps), up: String(preset.uploadKbps) };
  if (!isObject(value)) return { latency: "", down: "", up: "" };
  const ms = typeof value.latency === "string" ? durationSeconds(fromForm(value.latency)) : null;
  return {
    latency: ms === null ? "" : String(Math.round(ms * 1e6) / 1e3),
    down: typeof value.downloadKbps === "number" ? String(value.downloadKbps) : "",
    up: typeof value.uploadKbps === "number" ? String(value.uploadKbps) : "",
  };
}
/** The first problem of the custom fields as typed (latency from 0 ms, rates above 0; empty is fine), or "". */
export function networkProblem(fields: { latency: string; down: string; up: string }): string {
  const one = (name: string, text: string, opts: { min: number; above?: boolean }) => text.trim() ? (numberProblem(text, opts) && `${name}: ${numberProblem(text, opts)}`) : "";
  return one("Latency", fields.latency, { min: 0 }) || one("Download", fields.down, { min: 0, above: true }) || one("Upload", fields.up, { min: 0, above: true });
}
/** The custom `network` object for the fields as typed, or undefined when all are empty. */
export function networkValue(fields: { latency: string; down: string; up: string }): Json | undefined {
  const out: Record<string, Json> = {};
  if (fields.latency.trim()) out.latency = `${Number(fields.latency)}ms`;
  if (fields.down.trim()) out.downloadKbps = Number(fields.down);
  if (fields.up.trim()) out.uploadKbps = Number(fields.up);
  return Object.keys(out).length ? out : undefined;
}
/** Permissions Playwright grants by name (`browserContext.grantPermissions`). */
export const PERMISSIONS: readonly string[] = ["geolocation", "notifications", "camera", "microphone", "clipboard-read", "clipboard-write", "midi", "midi-sysex", "background-sync", "accelerometer", "gyroscope", "magnetometer", "ambient-light-sensor", "accessibility-events", "payment-handler", "storage-access", "local-fonts"];

/** Settings a flow's override replaces whole: its list or map is the list, not an addition to
 *  the profile's. */
export const REPLACED_WHOLE: readonly string[] = ["block", "ignore", "metrics", "context.extraHTTPHeaders", "context.permissions"];
/** Of those, the ones an empty list or map does not replace: the engine takes the profile's
 *  (`ContextSettings::over`). An empty `block`, `ignore` or `metrics` does replace. */
const EMPTY_INHERITS = ["context.extraHTTPHeaders", "context.permissions"];

// ---- Resolution ---------------------------------------------------------------------------

export type Viewport = { width: number; height: number };
/** The mobile settings a tablet or phone preset offers, as Playwright's device list has them
 *  for an iPad (gen 7) and an iPhone 12–14. */
export type Mobile = { isMobile: boolean; hasTouch: boolean; deviceScaleFactor: number };
export type Preset = Viewport & { id: string; label: string; kind: "desktop" | "tablet" | "phone"; mobile?: Mobile };
/** Playwright's page size when none is set. */
export const PLAYWRIGHT_VIEWPORT: Viewport = { width: 1280, height: 720 };
export const VIEWPORT_PRESETS: readonly Preset[] = [
  { id: "1920x1080", width: 1920, height: 1080, kind: "desktop", label: "1920 × 1080 · Full HD desktop" },
  { id: "1440x900", width: 1440, height: 900, kind: "desktop", label: "1440 × 900 · laptop" },
  { id: "1366x768", width: 1366, height: 768, kind: "desktop", label: "1366 × 768 · laptop" },
  { id: "1280x720", width: 1280, height: 720, kind: "desktop", label: "1280 × 720 · Playwright's default" },
  { id: "768x1024", width: 768, height: 1024, kind: "tablet", label: "768 × 1024 · tablet", mobile: { isMobile: true, hasTouch: true, deviceScaleFactor: 2 } },
  { id: "390x844", width: 390, height: 844, kind: "phone", label: "390 × 844 · phone", mobile: { isMobile: true, hasTouch: true, deviceScaleFactor: 3 } },
];
export const VIEWPORT_NOTE = "A larger page costs the browser more CPU and memory for every user. A smaller one can switch a responsive site to its tablet or phone layout.";
export const viewportText = (v: Viewport) => `${v.width} × ${v.height}`;
/** The preset of a size, if it is one. */
export function presetOf(value: unknown): Preset | undefined {
  return isObject(value) ? VIEWPORT_PRESETS.find((p) => p.width === value.width && p.height === value.height) : undefined;
}
/** `WIDTHxHEIGHT` as `bt validate --viewport` takes it (`×` and `X` too), each at least 1; or null. */
export function parseViewport(text: string): Viewport | null {
  const found = /^\s*(\d+)[x×X](\d+)\s*$/.exec(text);
  if (!found) return null;
  const [width, height] = [Number(found[1]), Number(found[2])];
  return width >= 1 && height >= 1 && width <= 0xffffffff && height <= 0xffffffff ? { width, height } : null;
}
/** A width or height as typed: a whole number of at least 1 (`bt check`'s `viewport`). */
export function sizeProblem(text: string): string {
  return /^\d+$/.test(text.trim()) && Number(text) >= 1 && Number(text) <= 0xffffffff ? "" : "A whole number of pixels, at least 1.";
}
/** The mobile settings of a preset that the effective settings do not have yet. */
export function missingMobile(preset: Preset | undefined, current: (key: string) => unknown): Partial<Mobile> {
  const out: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(preset?.mobile ?? {})) if (current(key) !== value) out[key] = value;
  return out as Partial<Mobile>;
}

// ---- Values written in code ---------------------------------------------------------------

/** Whether a form value is code: a string with an expression in it (`${env("T", "30s")}`). */
export function isCode(value: unknown): value is string {
  if (typeof value !== "string") return false;
  for (let i = 0; i < value.length; i++) {
    if (value.startsWith("$${", i)) { i += 2; continue; }
    if (value.startsWith("${", i)) return true;
  }
  return false;
}
/** The source text of a code value: `env("T", "30s")` for `${env("T", "30s")}`. */
export function codeSource(value: string): string {
  const inner = value.slice(2, -1);
  return value.startsWith("${") && value.endsWith("}") && !inner.includes("${") ? inner : "`" + value.replace(/\$\$\{/g, "\\${") + "`";
}
/** A form string as the text it stands for (`$${` is a `${` of the text), and back. */
export const fromForm = (value: string) => value.replace(/\$\$\{/g, "${");
export const toForm = (text: string) => text.replace(/\$\{/g, "$$${");

/** The value at `path` of a settings object, or the code that holds it: a value inside an object
 *  or list written as code is that code (`code`), not undefined. */
export function lookup(settings: unknown, path: Path): { value?: Json; code?: string } {
  let at: unknown = settings;
  for (const key of path) {
    if (isCode(at)) return { code: at };
    if (!isObject(at) && !Array.isArray(at)) return {};
    at = getIn(at, [key]);
  }
  return isCode(at) ? { code: at, value: at } : at === undefined ? {} : { value: at as Json };
}

// ---- Where a flow's value comes from ------------------------------------------------------

export type Origin = "default" | "profile" | "flow";
export type Effective = { origin: Origin; value?: Json; code?: string };
export const keyName = (path: Path) => path.join(".");
const emptyish = (path: Path, value: unknown) => EMPTY_INHERITS.includes(keyName(path)) && (Array.isArray(value) ? !value.length : isObject(value) && !Object.keys(value).length);
/** The value a setting has for a flow and where it comes from: its override, else the profile,
 *  else the default. `screenshots` and `context` merge per field, everything else is whole
 *  (`BrowserSettings::over`); an empty `extraHTTPHeaders` or `permissions` override is the
 *  profile's. For a profile's own form pass it as `flow` and nothing as `profile`. */
export function effective(profile: unknown, flow: unknown, path: Path): Effective {
  const own = lookup(flow, path);
  if (own.code !== undefined) return { origin: "flow", code: own.code, value: own.value };
  if (own.value !== undefined && !emptyish(path, own.value)) return { origin: "flow", value: own.value };
  const base = lookup(profile, path);
  if (base.code !== undefined) return { origin: "profile", code: base.code, value: base.value };
  if (base.value !== undefined && !emptyish(path, base.value)) return { origin: "profile", value: base.value };
  return { origin: "default" };
}
/** What applies when neither the flow nor the profile sets it, in words for a control.
 *  `baseUrl` is the profile's `http.baseUrl`, `timeout` the action timeout in force. */
export function defaultText(path: Path, context: { baseUrl?: unknown; timeout?: unknown } = {}): string {
  switch (keyName(path)) {
    case "viewport": return `${viewportText(PLAYWRIGHT_VIEWPORT)}, Playwright's`;
    case "timeout": return "30s, Playwright's";
    case "navigationTimeout": return typeof context.timeout === "string" && !isCode(context.timeout) ? `${context.timeout}, the action timeout` : "30s, Playwright's";
    case "capture": case "screenshots.onError": case "context.javaScriptEnabled": return "On";
    case "actionTimings": return "On in validation, off in load tests";
    case "metrics": return DEFAULT_METRICS.join(", ");
    case "screenshots.type": return "webp";
    case "screenshots.quality": return "80 for WebP, Chromium's for JPEG";
    case "context.locale": return "the browser's";
    case "context.timezoneId": return "the machine's";
    case "context.userAgent": return "Chromium's own";
    case "headlessIdentity": return "chrome";
    case "newUserContext": return "new";
    case "network": return "No throttling";
    case "context.ignoreHTTPSErrors": return "On (off when the profile verifies certificates)";
    case "context.deviceScaleFactor": return "1";
    case "context.isMobile": case "context.hasTouch": case "context.offline": case "context.bypassCSP": return "Off";
    case "context.colorScheme": return "light";
    case "context.reducedMotion": return "no-preference";
    case "context.serviceWorkers": return "allow";
    case "context.baseURL": return typeof context.baseUrl === "string" && context.baseUrl && !context.baseUrl.includes("${") ? `${context.baseUrl}, the profile's HTTP base URL` : "None: the profile has no fixed HTTP base URL";
    default: return "None";
  }
}

// ---- Edits --------------------------------------------------------------------------------

const CODE = "This setting is written as code. Edit it in the code view.";
/** `data` with the setting at `path` of the browser settings at `base` set to `value`, or taken
 *  out when it is undefined. Objects left empty go, up to `root` (the browser settings
 *  themselves; for a flow, its `overrides`), so the source keeps only what is set. A list,
 *  even an empty one, stays: `block: []` blocks nothing. */
export function editSetting(data: Json, base: Path, path: Path, value: unknown, root: Path = base): Json {
  const at = [...base, ...path];
  for (let i = root.length; i <= at.length; i++) if (isCode(getIn(data, at.slice(0, i)))) throw new Error(CODE);
  let next = value === undefined ? deleteIn(data, at) : setIn(data, at, value);
  if (value !== undefined) return next;
  for (let end = at.length - 1; end >= root.length; end--) {
    const parent = getIn(next, at.slice(0, end));
    if (isObject(parent) && !Object.keys(parent).length) next = deleteIn(next, at.slice(0, end));
    else break;
  }
  return next;
}
/** Several settings at once (a preset's mobile settings). */
export function editSettings(data: Json, base: Path, values: readonly [Path, unknown][], root: Path = base): Json {
  return values.reduce((next, [path, value]) => editSetting(next, base, path, value, root), data);
}

/** An edit of a list setting (`block`, `ignore`, `context.permissions`). */
export type ListEdit = { type: "add"; value?: string } | { type: "set"; index: number; value: string } | { type: "remove"; index: number } | { type: "move"; index: number; by: -1 | 1 };
/** `data` with one edit of the list at `path`. The list goes with its last item, unless
 *  `keepEmpty` (a flow's `[]` that blocks nothing of the profile's list). */
export function editList(data: Json, base: Path, path: Path, edit: ListEdit, root: Path = base, keepEmpty = false): Json {
  const at = [...base, ...path], list = getIn(data, at);
  if (list !== undefined && !Array.isArray(list)) throw new Error(CODE);
  const items = (list ?? []) as Json[];
  if (edit.type === "add") return editSetting(data, base, path, [...items, toForm(edit.value ?? "")], root);
  if (edit.index < 0 || edit.index >= items.length) throw new Error("The list changed. Select it again.");
  if (edit.type === "move") return moveIn(data, at, edit.index, Math.max(0, Math.min(items.length - 1, edit.index + edit.by)));
  if (isCode(items[edit.index]) && edit.type === "set") throw new Error(CODE);
  if (edit.type === "set") return setIn(data, [...at, edit.index], toForm(edit.value));
  const rest = items.filter((_, i) => i !== edit.index);
  return editSetting(data, base, path, rest.length || keepEmpty ? rest : undefined, root);
}

/** The `metrics` setting for a choice of metrics: `true` for the default set, `false` for none,
 *  else the list in results order. */
export function metricsValue(chosen: readonly string[]): Json {
  const picked = PAGE_METRICS.filter((m) => chosen.includes(m));
  if (!picked.length) return false;
  return picked.length === DEFAULT_METRICS.length && DEFAULT_METRICS.every((m) => picked.includes(m)) ? true : picked;
}
/** The metrics a `metrics` setting records. */
export function metricsChosen(value: unknown): string[] {
  if (value === false) return [];
  return Array.isArray(value) ? PAGE_METRICS.filter((m) => value.includes(m)) : [...DEFAULT_METRICS];
}

// ---- Checks, as `bt check` makes them -----------------------------------------------------

/** A timeout as typed: the project's duration syntax (`500ms`, `30s`, `1m30s`), above zero. */
export function durationProblem(text: string): string {
  const seconds = durationSeconds(text);
  if (seconds === null) return "Write a duration, for example 500ms, 30s or 1m30s.";
  return seconds > 0 ? "" : "A timeout must be longer than zero.";
}
/** A number as typed against a range: `min`/`max` inclusive, `min` exclusive with `above`. */
export function numberProblem(text: string, { min, max, above = false, whole = false }: { min?: number; max?: number; above?: boolean; whole?: boolean }): string {
  const value = Number(text);
  if (!text.trim() || !Number.isFinite(value) || (whole && !Number.isInteger(value))) return whole ? "A whole number." : "A number.";
  if (min !== undefined && (above ? value <= min : value < min)) return above ? `Above ${min}.` : max !== undefined ? `From ${min} to ${max}.` : `At least ${min}.`;
  if (max !== undefined && value > max) return min !== undefined ? `From ${min} to ${max}.` : `At most ${max}.`;
  return "";
}
/** The JPEG or WebP quality as `bt check` takes it: 1 to 100, and not with `type: "png"`. */
export function qualityProblem(text: string, type: unknown): string {
  return numberProblem(text, { min: 1, max: 100, whole: true }) || (type === "png" ? "Quality is for JPEG and WebP screenshots; PNG has none." : "");
}
/** One-line examples of the block and ignore patterns. */
export const PATTERN_EXAMPLES = "google-analytics.com: that host and its subdomains · *.doubleclick.net: only its subdomains · https://cdn.example.com/**/*.woff2: a URL (* is any text but /, ** any text)";

/** How many of `paths` a settings object sets: for a group's summary. */
export function countSet(settings: unknown, paths: readonly Path[]): number {
  return paths.filter((p) => { const found = lookup(settings, p); return found.value !== undefined || found.code !== undefined; }).length;
}

/** A setting's value in words, for what a flow takes from its profile: `390 × 844`, `On`. */
export function valueText(path: Path, value: unknown): string {
  if (isCode(value)) return `set in code: ${codeSource(value)}`;
  if (value === true) return "On";
  if (value === false) return keyName(path) === "metrics" ? "None" : "Off";
  if (keyName(path) === "viewport" && isObject(value)) return viewportText(value as Viewport);
  if (keyName(path) === "network") {
    if (value === "none") return "None";
    const preset = NETWORK_PRESETS.find((p) => p.id === value);
    if (preset) return preset.label;
    if (isObject(value)) {
      const d = networkDrafts(value);
      const parts = [d.latency && `${d.latency} ms latency`, d.down && `${d.down} kbit/s down`, d.up && `${d.up} kbit/s up`].filter(Boolean);
      return parts.length ? `Custom: ${parts.join(", ")}` : "Custom";
    }
  }
  if (keyName(path) === "context.geolocation" && isObject(value)) return `${value.latitude}, ${value.longitude}`;
  if (keyName(path) === "context.httpCredentials" && isObject(value)) return `user ${typeof value.username === "string" ? fromForm(value.username) : "?"}`;
  if (Array.isArray(value)) return value.length ? value.map((v) => typeof v === "string" ? fromForm(v) : String(v)).join(", ") : "None";
  if (isObject(value)) return Object.keys(value).length ? Object.entries(value).map(([k, v]) => `${k}: ${typeof v === "string" ? fromForm(v) : String(v)}`).join(", ") : "None";
  return typeof value === "string" ? fromForm(value) : String(value);
}
