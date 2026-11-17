import { isMap, isSeq, parseDocument, type Document, type Node } from "yaml";
import { editable, hasAliases } from "./yaml-cache.ts";
import { writeYaml } from "./yaml-write.ts";
import { dropRec } from "./recorded.ts";

export type Placement = "before" | "inside" | "after";
export type TreeNode = { kind: string; path: string[] };
/** Named items of a plan: a key in a mapping rather than an entry in a list. A shared
 * transaction (`fragment`) and a shared header set (`headerProfile`) sit under `shared`. */
const named = ["flow", "fragment", "headerProfile", "profile", "test"];
/** Where a named item of each kind is written in a plan file. */
export const collectionOf: Record<string, string[]> = { flow: ["flows"], fragment: ["shared", "transactions"], headerProfile: ["shared", "headers"], profile: ["profiles"], test: ["tests"] };
const containers = new Set(["flow", "fragment", "transaction", "parallel", "background", "retry", "repeat", "while", "forEach", "group", "once", "percent", "timeBox"]);
export function movable(node: TreeNode): boolean {
  // A flow or shared block that is a whole file of a project has nowhere to move to.
  if (!node.path.length) return false;
  // TypeScript: the steps of a flow. What is part of other code says so when it is dropped.
  if (node.path[0] === "@ts") return !["flow", "fragment", "profile", "test", "file"].includes(node.kind) && node.path.length > 2;
  return [...named, "workload"].includes(node.kind) || /^\d+$/.test(node.path.at(-2) ?? "");
}
export function accepts(source: TreeNode, target: TreeNode, placement: Placement): boolean {
  if (source.path[0] === "@ts" || target.path[0] === "@ts") return source.path[0] === "@ts" && target.path[0] === "@ts" && movable(source) && !source.path.every((s, i) => target.path[i] === s)
    && (placement === "inside" ? ["flow", "fragment", "transaction", "parallel", "group", "repeat", "retry", "background"].includes(target.kind) : movable(target));
  if (!movable(source) || source.path.every((s, i) => target.path[i] === s)) return false;
  if (named.includes(source.kind)) return placement !== "inside" && source.kind === target.kind;
  if (source.kind === "workload") return placement === "inside" ? target.kind === "test" : target.kind === "workload";
  if (placement === "inside") return containers.has(target.kind) || target.kind === "if";
  return /^\d+$/.test(target.path.at(-2) ?? "") && target.kind !== "workload";
}

/** Move existing YAML nodes, including their comments, without converting them to plain JS. */
export function moveNode(text: string, source: TreeNode, target: TreeNode, placement: Placement): { text: string; path: string[] } {
  if (!accepts(source, target, placement)) throw new Error("That item cannot be moved there.");
  const doc = editable(text);
  if (doc.errors.length) throw new Error("Fix the YAML errors before moving items.");
  // Only a plan with aliases can be broken by a move: read the result again just then.
  const aliases = hasAliases(doc);
  function serialize() {
    const next = writeYaml(doc);
    if (aliases) try { parseDocument(next).toJS(); } catch { throw new Error("This move would put a YAML alias before its anchor."); }
    return next;
  }
  const mapped = named.includes(source.kind);
  const sourcePath = mapped || source.kind === "workload" ? source.path : source.path.slice(0, -1);
  const parent = doc.getIn(sourcePath.slice(0, -1), true);
  let moved: unknown;
  let selected: unknown;
  if (mapped) {
    if (!isMap(parent)) throw new Error("The source item is no longer in this file.");
    const from = parent.items.findIndex(p => String(p.key) === sourcePath.at(-1));
    const to = parent.items.findIndex(p => String(p.key) === target.path.at(-1));
    if (from < 0 || to < 0) throw new Error("The outline changed. Select the item again.");
    const pair = parent.items[from];
    parent.items.splice(from, 1);
    let index = to + (placement === "after" ? 1 : 0);
    if (from < index) index--;
    parent.items.splice(index, 0, pair);
    return { text: serialize(), path: source.path };
  }
  if (!isSeq(parent)) throw new Error("Only items in the open file can be moved.");
  const from = Number(sourcePath.at(-1));
  moved = parent.items[from];
  if (!moved) throw new Error("The source item is no longer in this file.");
  selected = source.kind === "workload" ? moved : isMap(moved) ? moved.get(source.kind, true) : undefined;
  if (!selected) throw new Error("The outline changed. Select the item again.");
  const targetPath = placement === "inside"
    ? target.kind === "once" ? target.path : [...target.path, target.kind === "test" ? "flows" : target.kind === "if" ? "then" : "steps"]
    : (target.kind === "workload" ? target.path.slice(0, -1) : target.path.slice(0, -2));
  let destination = doc.getIn(targetPath, true);
  if (destination === undefined && placement === "inside") {
    doc.setIn(targetPath, doc.createNode([]));
    destination = doc.getIn(targetPath, true);
  }
  if (!isSeq(destination)) throw new Error("The destination is not an editable list in this file.");
  let index = placement === "inside" ? destination.items.length : Number(target.path.at(target.kind === "workload" ? -1 : -2)) + (placement === "after" ? 1 : 0);
  if (!Number.isInteger(index) || index < 0 || index > destination.items.length) throw new Error("The destination changed. Try again.");
  parent.items.splice(from, 1);
  if (parent === destination && from < index) index--;
  destination.items.splice(index, 0, moved as Node);
  function locate(value: unknown, path: string[]): string[] | undefined {
    if (value === selected) return path;
    if (isSeq(value)) {
      for (let i = 0; i < value.items.length; i++) { const found = locate(value.items[i], [...path, String(i)]); if (found) return found; }
    } else if (isMap(value)) {
      for (const pair of value.items) { const found = locate(pair.value, [...path, String(pair.key)]); if (found) return found; }
    }
  }
  const next = serialize();
  return { text: next, path: locate(doc.contents, []) ?? source.path };
}

export const elements = [
  { kind: "request", label: "HTTP request", value: { name: "New request", path: "/" } },
  { kind: "transaction", label: "Transaction", value: { name: "New transaction", steps: [] } },
  { kind: "parallel", label: "Parallel controller", value: { steps: [] } },
  { kind: "background", label: "Background (fork)", value: { name: "Keep alive", steps: [] } },
  { kind: "retry", label: "Retry", value: { times: 2, wait: "1s", steps: [] } },
  { kind: "endIfFailed", label: "End if failed", value: "iteration" },
  { kind: "repeat", label: "Repeat controller", value: { count: 1, steps: [] } },
  { kind: "while", label: "While controller", value: { condition: "false", steps: [] } },
  { kind: "if", label: "If controller", value: { condition: "true", then: [] } },
  { kind: "forEach", label: "For each controller", value: { in: ["value"], as: "item", steps: [] } },
  { kind: "group", label: "Untimed group", value: { name: "New group", steps: [] } },
  { kind: "once", label: "Once per user", value: [] },
  { kind: "percent", label: "Percentage chance", value: { of: 50, steps: [] } },
  { kind: "choose", label: "Choose a branch", value: { by: "random", options: [{ steps: [] }, { steps: [] }] } },
  { kind: "timeBox", label: "Time box", value: { for: "10s", steps: [] } },
  { kind: "stop", label: "Stop / loop action", value: "iteration" },
  { kind: "call", label: "Call shared transaction", value: "transaction" },
  { kind: "dummy", label: "Synthetic sample", value: { name: "New sample", status: 200 } },
  { kind: "sample", label: "Timed script sample", value: { name: "New script sample", script: { inline: "// Add your JavaScript here\n" } } },
  { kind: "counter", label: "Counter variable", value: { variable: "counter", start: 1 } },
  { kind: "random", label: "Random variable", value: { variable: "random", min: 1, max: 100 } },
  { kind: "throttle", label: "Rate limit", value: { rate: "120/min", scope: "workload" } },
  { kind: "think", label: "Think time", value: "1s" },
  { kind: "set", label: "Set variables", value: { variable: "value" } },
  { kind: "script", label: "JavaScript", value: { inline: "// Add your JavaScript here\n" } },
  { kind: "csv", label: "CSV data source", value: { file: "data.csv" } },
  { kind: "include", label: "Include file", value: "steps.yaml" },
];
/** The order writers keep for the keys of a plan file. */
const topOrder = ["version", "name", "description", "include", "seed", "tests", "profiles", "shared", "flows"];
/** Adds a missing top-level mapping at its place in that order. */
function topLevel(doc: Document.Parsed, key: string) {
  if (doc.has(key) || !isMap(doc.contents)) return;
  const items = doc.contents.items;
  const rank = topOrder.indexOf(key);
  let index = items.findIndex(pair => { const other = topOrder.indexOf(String(pair.key)); return other > rank; });
  if (index < 0) index = items.length;
  items.splice(index, 0, doc.createPair(key, doc.createNode({})));
}
/** Named items the explorer adds, by the kind asked for. */
const insertKinds: Record<string, string> = { test: "test", profile: "profile", flow: "flow", fragment: "fragment", headers: "headerProfile", headerProfile: "headerProfile" };
/** What a new named item starts as. A test runs the first flow once, for a minute; the first
 * profile is the default one. */
function seedOf(kind: string, flow: string, first: boolean): unknown {
  if (kind === "test") return { duration: "1m", flows: [{ flow, loops: 1 }] };
  if (kind === "profile") return first ? { default: true } : {};
  if (kind === "flow") return { name: "New flow", steps: [] };
  if (kind === "fragment") return { steps: [] };
  return {};
}
/** The default profile of a plan's `profiles`: the one marked `default: true`, or the only
 * one. */
export function defaultProfileOf(profiles: Record<string, any> | null | undefined): any {
  if (!profiles || typeof profiles !== "object") return undefined;
  const values = Object.values(profiles);
  return values.find((p) => p && typeof p === "object" && p.default === true) ?? (values.length === 1 ? values[0] : undefined);
}
/** The text of a new file in a project for a named item: flows/<id>.yaml,
 * shared/transactions/<id>.yaml or shared/headers/<id>.yaml. */
export function newItemFile(kind: string): { folder: string; stem: string; body: string } {
  if (kind === "flow") return { folder: "flows", stem: "flow", body: "name: New flow\nsteps: []\n" };
  if (kind === "headers" || kind === "headerProfile") return { folder: "shared/headers", stem: "headers", body: "{}\n" };
  return { folder: "shared/transactions", stem: "transaction", body: "steps: []\n" };
}
/** Whether an item of `kind` belongs to the plan as a whole (a test, a profile, a flow or
 * shared item of a single-file plan) rather than inside the node it was added from. */
export function planLevel(kind: string): boolean {
  return Object.hasOwn(insertKinds, kind);
}
/** The file an item of `kind` added from `target` is written in: plan-level items always go
 * to the plan file (""), whatever file the node they were added from is in. */
export function insertFileOf(target: { file?: string | null } | null, kind: string): string {
  return planLevel(kind) ? "" : target?.file ?? "";
}
/** The containers of a TypeScript flow that steps can be added to. */
const TS_CONTAINERS = ["flow", "fragment", "transaction", "parallel", "group", "repeat", "retry", "background"];
/** Whether steps can be added to a TypeScript node: inside a container, or before or after a step. */
export const tsContainer = (node: TreeNode) => TS_CONTAINERS.includes(node.kind);
export function canInsert(target: TreeNode | null): boolean {
  if (target?.path[0] === "@ts") return tsContainer(target) || movable(target);
  return !!target && (containers.has(target.kind) || target.kind === "if" || /^\d+$/.test(target.path.at(-2) ?? ""));
}
/** `flow` is the flow a new test starts with (in a project flows are files, not in this text). */
export function insertNode(text: string, target: TreeNode | null, kind: string, placement: Placement = "inside", flow?: string): { text: string; path: string[] } {
  const doc = editable(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before adding elements.");
  const item = insertKinds[kind];
  if (item) {
    const collection = collectionOf[item];
    if (!isMap(doc.getIn(collection, true))) { topLevel(doc, collection[0]); doc.setIn(collection, doc.createNode({})); }
    const entries = doc.getIn(collection, true);
    if (!isMap(entries)) throw new Error(`${collection.join(".")} must be a mapping.`);
    const stem = { flow: "flow", fragment: "transaction", headerProfile: "headers", profile: "profile", test: "test" }[item]!;
    let id = stem, number = 1;
    while (entries.has(id)) id = `${stem}${++number}`;
    const flows = doc.get("flows", true);
    const firstFlow = flow ?? (isMap(flows) && flows.items.length ? String(flows.items[0].key) : "main");
    let seed = seedOf(item, firstFlow, entries.items.length === 0);
    // A second profile starts with the default profile's base URL: without one every request
    // with a `path` has no base URL (`no-base-url`) and nothing can be validated or run.
    if (item === "profile" && entries.items.length) {
      const base = defaultProfileOf(entries.toJSON() as Record<string, any>)?.http?.baseUrl;
      if (base != null && base !== "") seed = { http: { baseUrl: base } };
    }
    entries.set(id, doc.createNode(seed));
    return { text: writeYaml(doc), path: [...collection, id] };
  }
  const element = elements.find(e => e.kind === kind);
  if (!element || !canInsert(target) || !target) throw new Error("Select a flow, controller or step first.");
  const nested = placement === "inside" && (containers.has(target.kind) || target.kind === "if");
  const path = nested ? target.kind === "once" ? target.path : [...target.path, target.kind === "if" ? "then" : "steps"] : target.path.slice(0, -2);
  let list = doc.getIn(path, true);
  if (list === undefined && nested) { doc.setIn(path, doc.createNode([])); list = doc.getIn(path, true); }
  if (!isSeq(list)) throw new Error("The destination is not an editable step list.");
  // Steps are written as a block list, also when the list was an empty `steps: []`.
  if (!list.items.length) list.flow = false;
  const index = nested ? list.items.length : Number(target.path.at(-2)) + (placement === "before" ? 0 : 1);
  if (!Number.isInteger(index) || index < 0 || index > list.items.length) throw new Error("Select the destination again.");
  list.items.splice(index, 0, doc.createNode({ [kind]: element.value }));
  return { text: writeYaml(doc), path: [...path, String(index), kind] };
}

export const elementGroups = [
  {label: 'Samplers', kinds: ['request', 'script', 'sample', 'dummy']},
  {label: 'Controllers', kinds: ['transaction', 'parallel', 'background', 'retry', 'repeat', 'while', 'if', 'forEach', 'group', 'once', 'percent', 'choose', 'timeBox', 'stop', 'endIfFailed']},
  {label: 'Timers', kinds: ['think', 'throttle']},
  {label: 'Data and configuration', kinds: ['csv', 'set', 'counter', 'random', 'include', 'call']},
];
/** What a TypeScript step answers to Disable: it has no disabled form. */
export const TS_DISABLE = "A TypeScript step cannot be disabled. Remove it, or comment it out in the code.";
export function canDisable(node: TreeNode | null): boolean {
  if (node?.path[0] === "@ts") return false;
  return !!node && /^\d+$/.test(node.path.at(-2) ?? '') && node.kind !== 'workload';
}
export function toggleEnabled(text: string, node: TreeNode): string {
  if (node.path[0] === "@ts") throw new Error(TS_DISABLE);
  if (!canDisable(node)) throw new Error('Select a step to enable or disable.');
  const doc = editable(text);
  if (doc.errors.length) throw new Error('Fix the YAML syntax before disabling elements.');
  const path = node.path.slice(0, -1);
  const target = doc.getIn(path, true);
  if (!isMap(target)) throw new Error('The element changed. Select it again.');
  if (target.get('enabled') === false) target.delete('enabled');
  else target.set('enabled', false);
  return writeYaml(doc);
}

/** Whether a node can be taken out of its file: steps, workloads and named items. */
export function canRemove(node: TreeNode | null): boolean {
  if (node?.path[0] === "@ts") return movable(node);
  if (!node || !node.path.length) return false;
  if (node.kind === "workload") return true;
  if (named.includes(node.kind)) return node.path.length === collectionOf[node.kind].length + 1;
  return /^\d+$/.test(node.path.at(-2) ?? "");
}
/** Removes a node and its comments; a collection left empty is removed with it. */
export function removeNode(text: string, node: TreeNode): string {
  if (!canRemove(node)) throw new Error("This item cannot be removed.");
  const doc = editable(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before removing elements.");
  const path = node.kind === "workload" || named.includes(node.kind) ? node.path : node.path.slice(0, -1);
  if (!doc.hasIn(path)) throw new Error("The outline changed. Select the item again.");
  doc.deleteIn(path);
  // An emptied collection goes too, and `shared` when nothing is left in it.
  for (let up = path.slice(0, -1); named.includes(node.kind) && up.length; up = up.slice(0, -1)) {
    const parent = doc.getIn(up, true);
    if (!isMap(parent) || parent.items.length) break;
    doc.deleteIn(up);
  }
  return writeYaml(doc);
}
/** Whether a node can be copied in place: any step. */
export function canDuplicate(node: TreeNode | null): boolean {
  if (node?.path[0] === "@ts") return movable(node);
  return !!node && /^\d+$/.test(node.path.at(-2) ?? "");
}
/** Puts a copy of a step right after it. The copy's requests carry no `rec`: a recording
 * belongs to the request it was made from. */
export function duplicateNode(text: string, node: TreeNode): { text: string; path: string[] } {
  if (!canDuplicate(node)) throw new Error("Only steps can be duplicated.");
  const doc = editable(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before duplicating elements.");
  const list = doc.getIn(node.path.slice(0, -2), true), index = Number(node.path.at(-2));
  if (!isSeq(list) || !isMap(list.items[index])) throw new Error("The outline changed. Select the item again.");
  const copy = (list.items[index] as Node).clone() as Node;
  dropRec(copy);
  list.items.splice(index + 1, 0, copy);
  return { text: writeYaml(doc), path: [...node.path.slice(0, -2), String(index + 1), node.path.at(-1)!] };
}
/** Marks one profile `default: true` and takes the mark off the others. */
export function setDefaultProfile(text: string, id: string): string {
  const doc = editable(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before editing profiles.");
  const profiles = doc.get("profiles", true);
  if (!isMap(profiles) || !profiles.has(id)) throw new Error(`Profile ${id} is not in this file.`);
  for (const pair of profiles.items) {
    const name = String(pair.key);
    // `default: true` is the first key of a profile.
    if (name === id) { if (isMap(pair.value)) { if (!pair.value.has("default")) pair.value.items.unshift(doc.createPair("default", true)); else pair.value.set("default", true); } else doc.setIn(["profiles", name], doc.createNode({ default: true })); }
    else if (isMap(pair.value)) pair.value.delete("default");
  }
  return writeYaml(doc);
}
/** Copies a profile under a new id, after the original. Profiles stand alone, so the copy
 * holds every setting itself; it is never the default one. */
export function duplicateProfile(text: string, id: string): { text: string; path: string[] } {
  const doc = editable(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before editing profiles.");
  const profiles = doc.get("profiles", true);
  if (!isMap(profiles)) throw new Error(`Profile ${id} is not in this file.`);
  const index = profiles.items.findIndex(pair => String(pair.key) === id);
  if (index < 0) throw new Error(`Profile ${id} is not in this file.`);
  let copy = `${id}-copy`, number = 1;
  while (profiles.has(copy)) copy = `${id}-copy${++number}`;
  const original = profiles.items[index].value;
  const clone = isMap(original) ? original.clone() : doc.createNode({});
  if (isMap(clone)) clone.delete("default");
  profiles.items.splice(index + 1, 0, doc.createPair(copy, clone));
  return { text: writeYaml(doc), path: ["profiles", copy] };
}
