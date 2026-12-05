// What the chat's agent asks Studio to do over its bridge (the `action` method of bridge.rs):
// show something (`open`), say what it shows (`view`; chat-view.ts), run a validation here
// (`validate`), start a load test on the Run tab (`run`), stop what runs here (`stop`), and
// save the validation shown as an HTTP flow (`save_http`). This module has what needs no
// window: the parameters, what they name, the options of a save and the replies. App.svelte does the rest; a new action is
// one case there and one tool in bt-agent.
//
// No reply holds a validation's inputs (which carry real secrets): the save is fed by
// `writeHar`, App.svelte's one use of them, and its reply is built from the analysis, the
// proposals and the import report of the HAR, in which every secret is a token. A secret
// proposal's value (that token) is left out as well.
import type { Backend, CorrelationChoice, CorrelationProposal, HarAnalysis, HarDelay, HarOptions, HarProjectImported, OutlineNode, RunRecord } from "./backend.ts";
import { comparableRun, SECTIONS, type Section } from "./chat-view.ts";
import { need, type BrowserStatus } from "./browser-support.ts";
import { parseViewport } from "./browser-settings.ts";
import { correlationChoice, groupProposals } from "./correlation-review.ts";
import { httpFlowId, takenFlowIds } from "./app-menu.ts";
import { exportBlocked, saveableFlows, type SaveableFlow } from "./validation-export.ts";
import { bridgeIndices, type ValidationItem, type ValidationOptions } from "./validation-state.ts";

/** An action as Studio's bridge hands it to the main window (`bt-agent-action`). */
export type AgentAction = { id: number; kind: string; params: Record<string, unknown> };
export const ACTION_KINDS = ["open", "view", "validate", "run", "stop", "save_http", "screenshot"];
export const unknownKind = (kind: string) => `Unknown action "${kind}": Studio does ${ACTION_KINDS.join(", ")}`;

type Kind = "string" | "boolean" | "number" | "object" | "array";
/** `params` when it has only the fields `shape` names, each of its kind. */
export function checkParams(params: unknown, shape: Record<string, Kind>): Record<string, unknown> {
  if (typeof params !== "object" || params === null || Array.isArray(params)) throw new Error("The parameters must be an object");
  for (const [key, value] of Object.entries(params)) {
    const kind = shape[key];
    if (!kind) throw new Error(`Unknown parameter \`${key}\`: use ${Object.keys(shape).join(", ")}`);
    const actual = Array.isArray(value) ? "array" : value === null ? "null" : typeof value;
    if (actual !== kind) throw new Error(`\`${key}\` must be ${kind === "object" || kind === "array" ? "an" : "a"} ${kind}`);
  }
  return params as Record<string, unknown>;
}

/** Resolve the original sample, even after the snapshot's last-100 window moves. */
export function chatScreenshot(state: { run: number; samples: ValidationItem[] }, params: Record<string, unknown>) {
  if (params.run !== state.run) throw new Error("The validation has changed. Read run_status again.");
  const index = params.index;
  if (typeof index !== "number" || !Number.isSafeInteger(index) || index < 0) throw new Error("Invalid screenshot index");
  const sample = state.samples[index];
  if (!sample || "flow" in sample || sample.kind !== "transaction" || !sample.screenshot?.base64) throw new Error("No screenshot retained for this transaction");
  const { mimeType, base64 } = sample.screenshot;
  return { mimeType, base64 };
}

/** A list as a reply says it: at most `max` names, then how many more. */
export function listed(names: string[], max = 30): string {
  if (!names.length) return "none";
  const shown = names.slice(0, max).map((n) => `\`${n}\``).join(", ");
  return names.length > max ? `${shown} and ${names.length - max} more` : shown;
}
/** At most `max` of `items`; `omitted` says how many were left out. */
function capped<T>(items: T[], max: number): { items: T[]; omitted: number } {
  return { items: items.slice(0, max), omitted: Math.max(0, items.length - max) };
}

/** The flow id (`flows/shop.ts#shop`) `name` stands for: the id itself, or a flow's file name
 * or export when only one flow has it. */
export function findFlow(name: string, flows: string[]): string {
  if (flows.includes(name)) return name;
  const found = flows.filter((flow) => takenFlowIds([flow]).includes(name));
  if (found.length === 1) return found[0];
  if (found.length > 1) throw new Error(`\`${name}\` names several flows: ${listed(found)}`);
  throw new Error(`No flow \`${name}\`: the flows are ${listed(flows)}`);
}

// ---- open -------------------------------------------------------------------------------

/** What `open` shows: a node of the explorer (a flow, a test, a profile), a file at a line,
 * a result of the validation (`index` in its samples), a saved run or a comparison of two on
 * the Results tab, or a tab as it is. `opened` is the reply. */
export type OpenTarget =
  | { kind: "node"; node: OutlineNode; opened: Record<string, unknown> }
  | { kind: "file"; file: string; line: number | null; opened: Record<string, unknown> }
  | { kind: "result"; index: number; opened: Record<string, unknown> }
  | { kind: "run"; id: string; opened: Record<string, unknown> }
  | { kind: "compare"; ids: [string, string]; opened: Record<string, unknown> }
  | { kind: "section"; section: Section; opened: Record<string, unknown> };

/** Whether `open` names saved runs, which Studio then reads for `openTarget`'s `runs`. */
export const opensRuns = (params: Record<string, unknown>) => "run" in params || "compare" in params;

/** The saved run `id` names, or why not, with the latest runs there are. */
function savedRun(id: unknown, runs: RunRecord[]): RunRecord {
  const run = runs.find((r) => r.id === id);
  if (run) return run;
  if (!runs.length) throw new Error("The project has no saved runs");
  const latest = [...runs].sort((a, b) => b.startedMs - a.startedMs).slice(0, 10).map((r) => `\`${r.id}\` (${r.name || r.test})`);
  throw new Error(`No saved run \`${String(id)}\`: the latest are ${latest.join(", ")}${runs.length > 10 ? `; results_list has all ${runs.length}` : ""}`);
}

/** What the parameters of `open` name. `files` are the project's files relative to its folder;
 * `samples` the results of the validation shown, which the chat numbers as its bridge lists
 * them; `runs` the project's saved runs (needed for `run` and `compare`). */
export function openTarget(params: unknown, place: { outline: OutlineNode[]; files: string[]; samples: ValidationItem[]; runs?: RunRecord[] }): OpenTarget {
  const p = checkParams(params, { flow: "string", test: "string", profile: "string", file: "string", line: "number", result: "number", run: "string", compare: "array", section: "string" });
  const named = ["flow", "test", "profile", "file", "result", "run", "compare", "section"].filter((key) => key in p);
  if (named.length !== 1) throw new Error("Name one thing to open: `flow`, `test`, `profile`, `file` (with `line`), `result`, `run`, `compare` or `section`");
  if ("line" in p && !("file" in p)) throw new Error("`line` goes with `file`");
  if (typeof p.section === "string") {
    const section = SECTIONS.find((s) => s === p.section);
    if (!section) throw new Error(`\`section\` is ${SECTIONS.join(", ")}`);
    return { kind: "section", section, opened: { section } };
  }
  if (typeof p.run === "string") {
    const run = savedRun(p.run, place.runs ?? []);
    return { kind: "run", id: run.id, opened: { run: run.id, name: run.name, test: run.test, status: run.status } };
  }
  if (Array.isArray(p.compare)) {
    if (p.compare.length !== 2) throw new Error("`compare` takes two saved runs' ids: Test A (the baseline), then Test B");
    const [a, b] = p.compare.map((id) => savedRun(id, place.runs ?? []));
    if (a.id === b.id) throw new Error("`compare` takes two different runs");
    for (const run of [a, b]) if (!comparableRun(run)) throw new Error(`The run \`${run.id}\` (${run.name || run.test}) cannot be compared: it is ${run.status}${run.totals ? "" : " and has no totals"}`);
    return { kind: "compare", ids: [a.id, b.id], opened: { compare: [{ run: a.id, name: a.name }, { run: b.id, name: b.name }] } };
  }
  if (typeof p.flow === "string") {
    const flows = place.outline.filter((n) => n.kind === "flow");
    const id = findFlow(p.flow, flows.map((n) => n.detail));
    const node = flows.find((n) => n.detail === id)!;
    return { kind: "node", node, opened: { flow: id, name: node.label } };
  }
  for (const kind of ["test", "profile"] as const) {
    const name = p[kind];
    if (typeof name !== "string") continue;
    const nodes = place.outline.filter((n) => n.kind === kind);
    const node = nodes.find((n) => n.label === name);
    if (!node) throw new Error(`No ${kind} \`${name}\`: the ${kind}s are ${listed(nodes.map((n) => n.label))}`);
    return { kind: "node", node, opened: { [kind]: name } };
  }
  if (typeof p.file === "string") {
    const file = p.file.replace(/^\.\//, "");
    if (!place.files.includes(file)) throw new Error(`\`${file}\` is not a file of the project: its files are ${listed(place.files)}`);
    const line = p.line === undefined ? null : Number(p.line);
    if (line !== null && (!Number.isInteger(line) || line < 1)) throw new Error("`line` must be a line number, from 1");
    return { kind: "file", file, line, opened: line === null ? { file } : { file, line } };
  }
  const result = Number(p.result);
  const indices = bridgeIndices(place.samples);
  if (!indices.length) throw new Error("Studio shows no validation: run one with studio_validate first");
  if (!Number.isInteger(result) || result < 0 || result >= indices.length) throw new Error(`Studio's validation has ${indices.length} results: \`result\` is their index, 0 to ${indices.length - 1}, as run_events lists them with source "studio"`);
  const item = place.samples[indices[result]];
  if ("flow" in item) throw new Error(`Result ${result} is where the flow \`${item.flow}\` starts, not a result: open one of its requests or transactions`);
  return { kind: "result", index: indices[result], opened: { result, name: item.name, kind: item.kind, ...(item.flowName ? { flow: item.flowName } : {}) } };
}

// ---- validate ---------------------------------------------------------------------------

/** A validation the chat starts in Studio: of `target` (a flow id, `all-sequential` or
 * `all-parallel`), with the user's options changed as asked, for this run only. */
export type ChatRun = { target: string; options: ValidationOptions };

export function chatRun(params: unknown, flows: string[], options: ValidationOptions): ChatRun {
  const p = checkParams(params, { flow: "string", parallel: "boolean", headed: "boolean", thinkTime: "boolean", viewport: "string" });
  if (typeof p.flow === "string" && p.parallel === true) throw new Error("`parallel` runs all flows: leave out `flow`, or `parallel` to validate one flow");
  if (!flows.length) throw new Error("The project has no flows to validate");
  const target = typeof p.flow === "string" ? findFlow(p.flow, flows) : p.parallel === true ? "all-parallel" : "all-sequential";
  const run: ValidationOptions = { ...options };
  if (typeof p.headed === "boolean") run.headed = p.headed;
  if (typeof p.thinkTime === "boolean") run.thinkTime = p.thinkTime;
  if (typeof p.viewport === "string") {
    const size = parseViewport(p.viewport);
    if (p.viewport.trim() && !size) throw new Error("`viewport` is WIDTHxHEIGHT, such as 1280x720, or \"\" for the flows' own page size");
    run.viewport = size ? `${size.width}x${size.height}` : "";
  }
  return { target, options: run };
}

/** What a run that drives a browser lacks, as bt says it, or "" when nothing is. Said to the
 * chat instead of the Browser support notice. */
export function browserMissing(status: BrowserStatus, headed: boolean): string {
  switch (need(status, headed)) {
    case "support": return `Browser support is not installed${status.missing ? ` (${status.missing})` : ""}: the user installs it in Studio (Settings, Browser support) or with \`bt browser install\``;
    case "chromium": return `Show browser needs full Chromium, which is not installed${status.missingHeaded ? ` (${status.missingHeaded})` : ""}: validate without \`headed\`, or the user installs it with \`bt browser install\``;
    case "endpoint": return `The browser servers of BT_BROWSER_ENDPOINT are not usable: ${status.endpoint?.error ?? "unknown error"}`;
    default: return "";
  }
}

// ---- run, stop --------------------------------------------------------------------------

/** A load test the chat starts in Studio, as Start test does: the test, and the name and
 * description its saved run gets (without them, those of the Run tab's form for that test). */
export type ChatLoadRun = { test: string; name?: string; description?: string };

export function chatLoadRun(params: unknown, tests: string[]): ChatLoadRun {
  const p = checkParams(params, { test: "string", name: "string", description: "string" });
  if (!tests.length) throw new Error("The project has no tests: add one to `tests` in breaktest.config.ts");
  if (typeof p.test !== "string" || !p.test) throw new Error(`Name the test to run with \`test\`: the tests are ${listed(tests)}`);
  if (!tests.includes(p.test)) throw new Error(`No test \`${p.test}\`: the tests are ${listed(tests)}`);
  const name = typeof p.name === "string" ? p.name.trim() : "";
  return { test: p.test, ...(name ? { name } : {}), ...(typeof p.description === "string" ? { description: p.description.trim() } : {}) };
}

/** What runs in Studio, as its Stop button sees it: `agent` when it is a validation the chat ran
 * itself (its own process, not Studio's). */
export type Running = { running: boolean; mode: "validate" | "run" | null; agent: boolean; stopping: boolean; forceStopping: boolean };

/** What `stop` does: how often Studio's Stop is pressed (the second press of a load test forces
 * it), and the reply. A load test stopped without `force` lets its users finish their iteration
 * and saves its results; forced, the engine is ended and its saved run may be incomplete. */
export function chatStop(params: unknown, state: Running): { presses: number; reply: Record<string, unknown> } {
  const p = checkParams(params, { force: "boolean" });
  const force = p.force === true;
  if (!state.running) throw new Error("Nothing is running in Studio: no load test and no validation");
  if (state.agent) throw new Error("The validation Studio shows is this chat's own (validate), not Studio's: run_stop cancels it");
  if (state.mode !== "run") {
    return { presses: state.stopping ? 0 : 1, reply: { stopping: true, kind: "validate", force: false, note: "Studio's validation is being cancelled; run_status reads what it got to." } };
  }
  const follow = "studio_view {wait} answers once it has ended; it is then a saved run (result_show).";
  if (force) {
    return { presses: state.forceStopping ? 0 : state.stopping ? 1 : 2, reply: { stopping: true, kind: "run", force: true, note: `The load test is ended at once, as Force stop does: its saved run may be incomplete (a stop without force saves the results). ${follow}` } };
  }
  if (state.stopping) return { presses: 0, reply: { stopping: true, kind: "run", force: state.forceStopping, note: `The load test is already stopping${state.forceStopping ? "" : ": its users finish their iteration; force: true ends it at once"}. ${follow}` } };
  return { presses: 1, reply: { stopping: true, kind: "run", force: false, note: `The load test is stopping: its users finish their iteration, then its results are saved; force: true ends it at once. ${follow}` } };
}

// ---- save_http --------------------------------------------------------------------------

/** The `HarOptions` the chat may set, by kind. */
const OPTION_SHAPE: Record<string, Kind> = { hosts: "array", baseUrl: "string", ignoreErrors: "boolean", addIndex: "boolean", idleSeconds: "number", delay: "object", includeSecHeaders: "boolean", separatePreflights: "boolean", uploads: "string", correlation: "object" };

/** The import wizard's options for a HAR of a browser validation, untouched (HarWizard.svelte:
 * every host, the first origin as base URL, the recorded pauses unless it ran without think
 * time, ids that link each request to its recording). */
export function harDefaults(analysis: HarAnalysis, ruleFiles: string[]): HarOptions {
  const origin = analysis.origins[0]?.[1];
  return {
    name: `${analysis.flowName ?? analysis.flowId ?? "Flow"} (HTTP)`,
    hosts: null,
    ignoreErrors: true,
    addIndex: false,
    idleSeconds: 4,
    delay: analysis.recordedThinkTime === false ? { mode: "none" } : { mode: "asRecorded", percent: 50 },
    thinkVariables: null,
    uploads: "saveFiles",
    correlation: correlationChoice([], {}, ruleFiles),
    recordedOrigin: origin,
    baseUrl: origin,
    includeSecHeaders: true,
    separatePreflights: false,
    recordIds: true,
  };
}

/** The wizard's defaults with what the chat set (`given`, checked against `OPTION_SHAPE`),
 * checked as the wizard checks them. The correlation choice is `correlationFor`'s. */
export function harOptions(analysis: HarAnalysis, given: Record<string, unknown>, ruleFiles: string[]): HarOptions {
  const options = harDefaults(analysis, ruleFiles);
  const all = analysis.hosts.map(([host]) => host);
  let chosen = all;
  if (given.hosts !== undefined) {
    const hosts = given.hosts as unknown[];
    const unknown = hosts.filter((h) => typeof h !== "string" || !all.includes(h));
    if (unknown.length) throw new Error(`Not a host of the validation: ${listed(unknown.map(String))}; its hosts are ${listed(all)}`);
    if (!hosts.length) throw new Error("`hosts` needs at least one host");
    chosen = all.filter((host) => hosts.includes(host));
    options.hosts = chosen.length === all.length ? null : chosen;
  }
  const origins = analysis.origins.filter(([host]) => chosen.includes(host)).map(([, origin]) => origin);
  let base = origins[0];
  if (typeof given.baseUrl === "string") {
    base = given.baseUrl.trim();
    if (base) {
      let ok = false;
      try { const url = new URL(base); ok = /^https?:\/\//i.test(base) && !url.username && !url.password && !url.search && !url.hash; } catch { /* said below */ }
      if (!ok) throw new Error("`baseUrl` must be an HTTP or HTTPS URL without credentials, a query or a fragment");
    }
  }
  options.baseUrl = base || undefined;
  options.recordedOrigin = base ? (origins.includes(base) ? base : origins[0]) : undefined;
  for (const key of ["ignoreErrors", "addIndex", "includeSecHeaders", "separatePreflights"] as const) {
    if (typeof given[key] === "boolean") options[key] = given[key] as boolean;
  }
  if (given.idleSeconds !== undefined) {
    const seconds = Number(given.idleSeconds);
    if (!Number.isInteger(seconds) || seconds < 1 || seconds > 3600) throw new Error("`idleSeconds` must be a whole number of seconds, 1 to 3600");
    options.idleSeconds = seconds;
  }
  if (given.uploads !== undefined) {
    if (!["saveFiles", "referenceOnly", "recordedBody"].includes(given.uploads as string)) throw new Error("`uploads` is saveFiles, referenceOnly or recordedBody");
    options.uploads = given.uploads as HarOptions["uploads"];
  }
  if (given.delay !== undefined) options.delay = harDelay(given.delay as Record<string, unknown>, analysis);
  return options;
}

/** A transaction delay as the chat gives it; what it leaves out is the wizard's default. */
function harDelay(given: Record<string, unknown>, analysis: HarAnalysis): HarDelay {
  const d = checkParams(given, { mode: "string", percent: "number", ms: "number", minMs: "number", maxMs: "number" });
  const whole = (key: string, fallback: number, max = 3_600_000) => {
    const value = d[key] === undefined ? fallback : Number(d[key]);
    if (!Number.isInteger(value) || value < 0 || value > max) throw new Error(`\`delay.${key}\` must be a whole number, 0 to ${max}`);
    return value;
  };
  switch (d.mode) {
    case "asRecorded":
      if (analysis.recordedThinkTime === false) throw new Error("The validation ran without think time, so it recorded no pauses: choose another `delay.mode`, or validate with thinkTime");
      return { mode: "asRecorded", percent: whole("percent", 50, 1000) };
    case "fixed": return { mode: "fixed", ms: whole("ms", 1000) };
    case "random": case "gaussian": {
      const minMs = whole("minMs", 5000), maxMs = whole("maxMs", 25000);
      if (minMs > maxMs) throw new Error("`delay.minMs` cannot be more than `delay.maxMs`");
      return { mode: d.mode, minMs, maxMs };
    }
    case "none": return { mode: "none" };
    default: throw new Error("`delay.mode` is asRecorded, fixed, random, gaussian or none");
  }
}

/** Whether the import applies `proposal` (bt-import's `Choice::applies`): a secret always. */
export function applies(choice: CorrelationChoice, proposal: CorrelationProposal): boolean {
  if (proposal.input === "secret") return true;
  if (choice.skip.includes(proposal.id)) return false;
  if (choice.include.includes(proposal.id)) return true;
  if (proposal.input) return proposal.enabled;
  return proposal.generic ? choice.generic : !choice.noRules;
}

/** The correlation choice the chat asked for (`skip` and `include` proposal ids, `generic`,
 * `noRules`) over the proposals; without one, the wizard's. A secret cannot be skipped. */
export function correlationFor(proposals: CorrelationProposal[], given: unknown, ruleFiles: string[]): CorrelationChoice {
  const base = correlationChoice(proposals, {}, ruleFiles);
  if (given === undefined) return base;
  const c = checkParams(given, { skip: "array", include: "array", generic: "boolean", noRules: "boolean" });
  const ids = (key: "skip" | "include") => {
    const list = (c[key] ?? []) as unknown[];
    const unknown = list.filter((id) => typeof id !== "string" || !proposals.some((p) => p.id === id));
    if (unknown.length) throw new Error(`No proposal ${listed(unknown.map(String))} in \`correlation.${key}\`: the proposals are ${listed(proposals.map((p) => p.id), 20)} (preview lists them)`);
    return list as string[];
  };
  const skip = ids("skip"), include = ids("include");
  const both = skip.filter((id) => include.includes(id));
  if (both.length) throw new Error(`${listed(both)} is in both \`skip\` and \`include\``);
  const secret = skip.filter((id) => proposals.find((p) => p.id === id)?.input === "secret");
  if (secret.length) throw new Error(`${listed(secret)} is a secret: a secret is always read with vu.secret(), so it cannot be skipped`);
  const choice: CorrelationChoice = { noRules: c.noRules === true, generic: c.generic === true, skip: [], include: [], ruleFiles };
  // Only what changes a proposal from how the choice applies it is named, as the wizard does.
  const byDefault = (p: CorrelationProposal) => applies(choice, p);
  choice.skip = proposals.filter((p) => skip.includes(p.id) && byDefault(p)).map((p) => p.id);
  choice.include = proposals.filter((p) => include.includes(p.id) && !byDefault(p)).map((p) => p.id);
  return choice;
}

/** How many inputs and correlations a choice applies. */
export function appliedCounts(proposals: CorrelationProposal[], choice: CorrelationChoice): { inputs: number; correlations: number } {
  const on = proposals.filter((p) => applies(choice, p));
  return { inputs: on.filter((p) => p.input).length, correlations: on.filter((p) => !p.input).length };
}

const VALUE_CHARS = 40;
/** A proposal as the chat reads it: no secret's value (a token), other values cut short. */
export function proposalReply(p: CorrelationProposal, choice: CorrelationChoice): Record<string, unknown> {
  const value = p.value.length > VALUE_CHARS ? `${p.value.slice(0, VALUE_CHARS)}…` : p.value;
  return { id: p.id, group: p.group, name: p.name, variable: p.variable, enabled: p.enabled, applied: applies(choice, p), ...(p.input ? { input: p.input } : {}), ...(p.generic ? { generic: true } : {}), targets: p.targets.length, sourceLabel: p.sourceLabel, ...(p.input === "secret" ? {} : { value }) };
}

const SHOWN_OPTIONS = ["name", "hosts", "baseUrl", "ignoreErrors", "addIndex", "idleSeconds", "delay", "includeSecHeaders", "separatePreflights", "uploads"] as const;

/** What `preview` answers: the flows that can be saved, what the HAR holds, the options a save
 * would use, and the proposals to choose from. Lists are cut; `…Omitted` says by how many. */
export function previewReply(flows: SaveableFlow[], flow: SaveableFlow, flowId: string, analysis: HarAnalysis, options: HarOptions, proposals: CorrelationProposal[], choice: CorrelationChoice): Record<string, unknown> {
  const hosts = capped(analysis.hosts, 30), inputs = capped(analysis.inputs ?? [], 40), uploads = capped(analysis.uploads, 20);
  const ordered = capped(groupProposals(proposals).flatMap((g) => g.items), 60);
  const shown = Object.fromEntries(SHOWN_OPTIONS.map((key) => [key, options[key] ?? null]));
  return {
    preview: true,
    flows: flows.slice(0, 20),
    flow: flow.id,
    flowId,
    analysis: {
      requests: analysis.requests,
      hosts: hosts.items, ...(hosts.omitted ? { hostsOmitted: hosts.omitted } : {}),
      origins: analysis.origins.slice(0, 30).map(([, origin]) => origin),
      inputs: inputs.items.map(({ name, source, file }) => (file ? { name, source, file } : { name, source })), ...(inputs.omitted ? { inputsOmitted: inputs.omitted } : {}),
      recordedThinkTime: analysis.recordedThinkTime !== false,
      explicitTransactions: analysis.explicitTransactions,
      ...(uploads.items.length ? { uploads: uploads.items } : {}), ...(uploads.omitted ? { uploadsOmitted: uploads.omitted } : {}),
    },
    options: shown,
    proposals: ordered.items.map((p) => proposalReply(p, choice)), ...(ordered.omitted ? { proposalsOmitted: ordered.omitted } : {}),
    applied: appliedCounts(proposals, choice),
    note: "Nothing was changed. Call again without preview to save; `options` changes the above, `options.correlation` takes proposal ids to `skip` or `include`. Secrets are always applied.",
  };
}

/** What a save answers: the new flow (`flow` is its id in the plan, as validate takes it, when
 * Studio found it after reading the project again), its file, counts, the importer's notes,
 * and what was applied. The import adds no test: the flow is part of the project without one. */
export function importReply(imported: HarProjectImported, root: string, flow: string | null, proposals: CorrelationProposal[], choice: CorrelationChoice): Record<string, unknown> {
  const file = imported.path.startsWith(`${root}/`) ? imported.path.slice(root.length + 1) : `flows/${imported.flow}.ts`;
  const notes = capped(imported.notes, 20);
  return {
    flow: flow ?? `${file}#${imported.flow}`,
    flowId: imported.flow,
    file,
    requests: imported.requests,
    transactions: imported.transactions,
    notes: notes.items.map((n) => (n.length > 300 ? `${n.slice(0, 300)}…` : n)), ...(notes.omitted ? { notesOmitted: notes.omitted } : {}),
    applied: appliedCounts(proposals, choice),
  };
}

/** Why the validation shown cannot be saved for the chat, or "". */
export function saveBlocked(state: { running: boolean; agent: boolean; inputsCut: boolean; samples: ValidationItem[] }): string {
  if (state.running) return "A validation is running in Studio: save it once it has finished";
  if (state.agent) return "The validation Studio shows was run by the chat's own validate tool, which keeps no input data or secrets, so it cannot be saved as an HTTP flow: run it in Studio with studio_validate, then save that";
  if (!state.samples.length) return "Studio shows no validation: run the browser flow with studio_validate first";
  return exportBlocked(state);
}

export type SaveDeps = {
  state: { running: boolean; agent: boolean; inputsCut: boolean; samples: ValidationItem[] };
  /** Why Studio cannot save now (its import wizard is open), or "". */
  busy: string;
  /** The project folder, its breaktest.config.ts, and its flows' ids. */
  root: string;
  manifest: string;
  flows: string[];
  api: Pick<Backend, "harAnalyze" | "harCorrelations" | "harImportProject" | "validationHarDiscard" | "ruleFiles">;
  /** Writes the HAR of one flow of the validation shown (`validationHar`); returns its path. */
  writeHar(flow: string): Promise<string>;
  /** Saves unsaved text before the import changes files; false when it could not. */
  save(): Promise<boolean>;
  /** Reads the project again and shows the new flow (its file); the flow's id when found. */
  show(file: string, notes: string[]): Promise<string | null>;
};

/** `save_http`: the validation shown, one browser flow of it, as a new HTTP flow of the project,
 * done as the wizard does it with the wizard's defaults and what the chat set. `preview` changes
 * nothing. The HAR is always deleted again. */
export async function saveHttp(params: unknown, deps: SaveDeps): Promise<Record<string, unknown>> {
  const p = checkParams(params, { flow: "string", preview: "boolean", flowId: "string", options: "object" });
  const given = checkParams(p.options ?? {}, OPTION_SHAPE);
  const blocked = saveBlocked(deps.state);
  if (blocked) throw new Error(blocked);
  if (deps.busy) throw new Error(deps.busy);
  const flows = saveableFlows(deps.state.samples);
  if (!flows.length) throw new Error("The validation Studio shows has no browser requests to save: validate a browser flow with studio_validate first");
  const names = flows.map((f) => (f.id ? `${f.id} (${f.name})` : f.name));
  const flow = typeof p.flow === "string" ? flows.find((f) => f.id === p.flow || f.name === p.flow) : flows.length === 1 ? flows[0] : undefined;
  if (!flow) throw new Error(typeof p.flow === "string" ? `The validation has no browser flow \`${p.flow}\`: it has ${listed(names)}` : `The validation has several browser flows: name one with \`flow\`: ${listed(names)}`);
  const taken = takenFlowIds(deps.flows);
  if (typeof p.flowId === "string") {
    if (!/^[A-Za-z0-9_][A-Za-z0-9_-]*$/.test(p.flowId)) throw new Error("`flowId` takes letters, digits, `_` and `-`, and does not start with `-`");
    if (taken.includes(p.flowId)) throw new Error(`The project has a flow \`${p.flowId}\` already: choose another \`flowId\``);
  }
  const har = await deps.writeHar(flow.id);
  try {
    const analysis = await deps.api.harAnalyze(har);
    const flowId = typeof p.flowId === "string" ? p.flowId : httpFlowId(analysis.flowId, analysis.flowName, taken);
    const ruleFiles = await deps.api.ruleFiles(deps.root).catch(() => [] as string[]);
    const options = harOptions(analysis, given, ruleFiles);
    const proposals = await deps.api.harCorrelations(har, { ...options, correlation: correlationChoice([], {}, ruleFiles) });
    const choice = correlationFor(proposals, given.correlation, ruleFiles);
    if (p.preview === true) return previewReply(flows, flow, flowId, analysis, options, proposals, choice);
    if (!(await deps.save())) throw new Error("Studio could not save the project's unsaved changes, so nothing was imported");
    const imported = await deps.api.harImportProject(har, deps.manifest, flowId, { ...options, correlation: choice });
    const shown = await deps.show(imported.path, [`Imported ${imported.requests} requests in ${imported.transactions} transactions`, ...imported.notes]);
    return importReply(imported, deps.root, shown, proposals, choice);
  } finally {
    await deps.api.validationHarDiscard(har).catch(() => {});
  }
}
