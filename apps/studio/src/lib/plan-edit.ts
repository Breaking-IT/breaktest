import { isMap, isSeq, parseDocument, type Node } from "yaml";
import { dropRec } from "./recorded.ts";

export type Placement = "before" | "inside" | "after";
export type TreeNode = { kind: string; path: string[] };
const containers = new Set(["flow", "fragment", "transaction", "parallel", "background", "retry", "repeat", "while", "forEach", "group", "once", "percent", "timeBox"]);
export function movable(node: TreeNode): boolean {
  // A flow or shared block that is a whole file of a project has nowhere to move to.
  if (!node.path.length) return false;
  return ["flow", "fragment", "profile", "test", "workload"].includes(node.kind) || /^\d+$/.test(node.path.at(-2) ?? "");
}
export function accepts(source: TreeNode, target: TreeNode, placement: Placement): boolean {
  if (!movable(source) || source.path.every((s, i) => target.path[i] === s)) return false;
  if (["flow", "fragment", "profile", "test"].includes(source.kind)) return placement !== "inside" && source.kind === target.kind;
  if (source.kind === "workload") return placement === "inside" ? target.kind === "test" : target.kind === "workload";
  if (placement === "inside") return containers.has(target.kind) || target.kind === "if";
  return /^\d+$/.test(target.path.at(-2) ?? "") && target.kind !== "workload";
}

/** Move existing YAML nodes, including their comments, without converting them to plain JS. */
export function moveNode(text: string, source: TreeNode, target: TreeNode, placement: Placement): { text: string; path: string[] } {
  if (!accepts(source, target, placement)) throw new Error("That item cannot be moved there.");
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error("Fix the YAML errors before moving items.");
  function serialize() {
    const next = doc.toString({ lineWidth: 0 });
    try { parseDocument(next).toJS(); } catch { throw new Error("This move would put a YAML alias before its anchor."); }
    return next;
  }
  const mapped = ["flow", "fragment", "profile", "test"].includes(source.kind);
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
    ? target.kind === "once" ? target.path : [...target.path, target.kind === "test" ? "workloads" : target.kind === "if" ? "then" : "steps"]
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
  { kind: "call", label: "Call fragment", value: "fragment" },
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
export function canInsert(target: TreeNode | null): boolean {
  return !!target && (containers.has(target.kind) || target.kind === "if" || /^\d+$/.test(target.path.at(-2) ?? ""));
}
/** `flow` is the flow a new test starts with (in a project flows are files, not in this text). */
export function insertNode(text: string, target: TreeNode | null, kind: string, placement: Placement = "inside", flow?: string): { text: string; path: string[] } {
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before adding elements.");
  if (kind === "test" || kind === "profile") {
    const collection = kind === "test" ? "tests" : "profiles";
    if (!isMap(doc.get(collection, true))) doc.set(collection, doc.createNode({}));
    const entries = doc.get(collection, true);
    if (!isMap(entries)) throw new Error(`${collection} must be a mapping.`);
    let id = kind, number = 1;
    while (entries.has(id)) id = `${kind}${++number}`;
    const flows = doc.get("flows", true);
    const firstFlow = flow ?? (isMap(flows) && flows.items.length ? String(flows.items[0].key) : "main");
    // The first profile is the default one: validation and workloads that name none use it.
    entries.set(id, doc.createNode(kind === "test" ? { workloads: [{ flow: firstFlow, users: 1, iterations: 1 }] } : entries.items.length ? { variables: {} } : { default: true, variables: {} }));
    return { text: doc.toString({ lineWidth: 0 }), path: [collection, id] };
  }
  if (kind === "flow" || kind === "fragment") {
    const collection = kind === "flow" ? "flows" : "fragments";
    if (!doc.has(collection)) doc.set(collection, doc.createNode({}));
    const flows = doc.get(collection, true);
    if (!isMap(flows)) throw new Error(`${collection} must be a mapping.`);
    let id = kind, number = 1;
    while (flows.has(id)) id = `${kind}${++number}`;
    flows.set(id, doc.createNode(kind === "flow" ? { name: "New flow", steps: [] } : { steps: [] }));
    return { text: doc.toString({ lineWidth: 0 }), path: [collection, id] };
  }
  const element = elements.find(e => e.kind === kind);
  if (!element || !canInsert(target) || !target) throw new Error("Select a flow, controller or step first.");
  const nested = placement === "inside" && (containers.has(target.kind) || target.kind === "if");
  const path = nested ? target.kind === "once" ? target.path : [...target.path, target.kind === "if" ? "then" : "steps"] : target.path.slice(0, -2);
  let list = doc.getIn(path, true);
  if (list === undefined && nested) { doc.setIn(path, doc.createNode([])); list = doc.getIn(path, true); }
  if (!isSeq(list)) throw new Error("The destination is not an editable step list.");
  const index = nested ? list.items.length : Number(target.path.at(-2)) + (placement === "before" ? 0 : 1);
  if (!Number.isInteger(index) || index < 0 || index > list.items.length) throw new Error("Select the destination again.");
  list.items.splice(index, 0, doc.createNode({ [kind]: element.value }));
  return { text: doc.toString({ lineWidth: 0 }), path: [...path, String(index), kind] };
}

export const elementGroups = [
  {label: 'Samplers', kinds: ['request', 'script', 'sample', 'dummy']},
  {label: 'Controllers', kinds: ['transaction', 'parallel', 'background', 'retry', 'repeat', 'while', 'if', 'forEach', 'group', 'once', 'percent', 'choose', 'timeBox', 'stop', 'endIfFailed']},
  {label: 'Timers', kinds: ['think', 'throttle']},
  {label: 'Data and configuration', kinds: ['csv', 'set', 'counter', 'random', 'include', 'call']},
];
export function canDisable(node: TreeNode | null): boolean {
  return !!node && (node.kind === 'test' || /^\d+$/.test(node.path.at(-2) ?? '')) && node.kind !== 'workload';
}
export function toggleEnabled(text: string, node: TreeNode): string {
  if (!canDisable(node)) throw new Error('Select a step or test to enable or disable.');
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error('Fix the YAML syntax before disabling elements.');
  const path = node.kind === 'test' ? node.path : node.path.slice(0, -1);
  const target = doc.getIn(path, true);
  if (!isMap(target)) throw new Error('The element changed. Select it again.');
  if (target.get('enabled') === false) target.delete('enabled');
  else target.set('enabled', false);
  return doc.toString({lineWidth: 0});
}

const mapped = ["flow", "fragment", "test", "profile", "headerProfile"];
/** Whether a node can be taken out of its file: steps, workloads and named top-level items. */
export function canRemove(node: TreeNode | null): boolean {
  if (!node || !node.path.length) return false;
  if (node.kind === "workload") return true;
  if (mapped.includes(node.kind)) return node.path.length === 2;
  return /^\d+$/.test(node.path.at(-2) ?? "");
}
/** Removes a node and its comments; a collection left empty is removed with it. */
export function removeNode(text: string, node: TreeNode): string {
  if (!canRemove(node)) throw new Error("This item cannot be removed.");
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before removing elements.");
  const path = node.kind === "workload" || mapped.includes(node.kind) ? node.path : node.path.slice(0, -1);
  if (!doc.hasIn(path)) throw new Error("The outline changed. Select the item again.");
  doc.deleteIn(path);
  const parent = doc.getIn(path.slice(0, -1), true);
  if (mapped.includes(node.kind) && isMap(parent) && parent.items.length === 0) doc.deleteIn(path.slice(0, -1));
  return doc.toString({ lineWidth: 0 });
}
/** Whether a node can be copied in place: any step. */
export function canDuplicate(node: TreeNode | null): boolean {
  return !!node && /^\d+$/.test(node.path.at(-2) ?? "");
}
/** Puts a copy of a step right after it. The copy's requests carry no `rec`: a recording
 * belongs to the request it was made from. */
export function duplicateNode(text: string, node: TreeNode): { text: string; path: string[] } {
  if (!canDuplicate(node)) throw new Error("Only steps can be duplicated.");
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before duplicating elements.");
  const list = doc.getIn(node.path.slice(0, -2), true), index = Number(node.path.at(-2));
  if (!isSeq(list) || !isMap(list.items[index])) throw new Error("The outline changed. Select the item again.");
  const copy = (list.items[index] as Node).clone() as Node;
  dropRec(copy);
  list.items.splice(index + 1, 0, copy);
  return { text: doc.toString({ lineWidth: 0 }), path: [...node.path.slice(0, -2), String(index + 1), node.path.at(-1)!] };
}
/** Marks one profile `default: true` and takes the mark off the others. */
export function setDefaultProfile(text: string, id: string): string {
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error("Fix the YAML syntax before editing profiles.");
  const profiles = doc.get("profiles", true);
  if (!isMap(profiles) || !profiles.has(id)) throw new Error(`Profile ${id} is not in this file.`);
  for (const pair of profiles.items) {
    const name = String(pair.key);
    if (name === id) { if (isMap(pair.value)) pair.value.set("default", true); else doc.setIn(["profiles", name], doc.createNode({ default: true })); }
    else if (isMap(pair.value)) pair.value.delete("default");
  }
  return doc.toString({ lineWidth: 0 });
}
