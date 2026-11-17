// The explorer's tree, changed at once by an edit made in the explorer (move, remove,
// duplicate, enable/disable, add) before the check of the new text comes back; and the
// check's tree merged into the one shown, so that only rows that changed are drawn again.
//
// A node's path is its place in its file: `[...list, index, kind]` for a step,
// `[...test, "flows", index]` for a workload, a collection and an id for named items. Taking
// an item out of a list, or putting one in, changes the index of the items after it in that
// list, and with it the paths of everything inside them: they are shifted here as the text
// edit shifts them. Steps of an included file sit in the tree among the plan's own, with paths
// in their own file; only nodes of the edited file are shifted.
import { nodeKey, type OutlineNode } from "./backend.ts";
import type { Placement } from "./plan-edit.ts";

type N = OutlineNode;

/** Named items: their path is a collection and an id, which no edit of their siblings changes. */
const NAMED = new Set(["flow", "fragment", "headerProfile", "profile", "test"]);
/** Where a list sits among its owner's children: a flow shows setup, steps and teardown; an if
 * shows then before else. */
const LIST_ORDER: Record<string, number> = { setup: 0, flows: 1, steps: 1, then: 1, options: 2, teardown: 3, else: 3 };

const equalPaths = (a: string[], b: string[]) => a.length === b.length && a.every((s, i) => s === b[i]);
/** The list an item is in and its index there. */
const listOf = (node: N) => node.kind === "workload" ? node.path.slice(0, -1) : node.path.slice(0, -2);
const indexOf = (path: string[], kind: string) => Number(path.at(kind === "workload" ? -1 : -2));
const rank = (list: string[]) => LIST_ORDER[list[0] ?? "steps"] ?? 1;

/** The node and its ancestors, outermost first, or null. */
function chain(nodes: N[], key: string): N[] | null {
  for (const node of nodes) {
    if (nodeKey(node) === key) return [node];
    const inner = chain(node.children, key);
    if (inner) return [node, ...inner];
  }
  return null;
}

/** `nodes` with the last of `ancestors` replaced by `next` (its ancestors copied); null
 * removes it. */
function replace(nodes: N[], ancestors: N[], next: N | null): N[] {
  const [head, ...rest] = ancestors;
  const index = nodes.indexOf(head);
  if (index < 0) throw new Error("The outline changed.");
  const copy = nodes.slice();
  if (rest.length) copy[index] = { ...head, children: replace(head.children, rest, next) };
  else if (next) copy[index] = next;
  else copy.splice(index, 1);
  return copy;
}

/** A node and its children with the path prefix `from` replaced by `to`. `fresh` drops their
 * row identities: for a copy. */
function rebase(node: N, from: string[], to: string[], fresh = false): N {
  const out: N = { ...node, path: [...to, ...node.path.slice(from.length)], children: node.children.map((child) => rebase(child, from, to, fresh)) };
  if (fresh) delete out.uid;
  return out;
}

/** Every node of `file` in `list` at an index from `from` on, and what is inside it, moved by
 * `delta` places; `skip` (the item being placed) is left as it is. */
function shift(nodes: N[], file: string, list: string[], from: number, delta: number, skip: N | null): N[] {
  const depth = list.length;
  const moved = (path: string[]) => {
    if (path.length <= depth || !list.every((s, i) => path[i] === s) || !/^\d+$/.test(path[depth])) return path;
    const index = Number(path[depth]);
    return index < from ? path : [...list, String(index + delta), ...path.slice(depth + 1)];
  };
  const visit = (node: N): N => {
    if (node === skip) return node;
    const path = (node.file ?? "") === file ? moved(node.path) : node.path;
    let changed = path !== node.path;
    const children = node.children.map((child) => { const next = visit(child); if (next !== child) changed = true; return next; });
    return changed ? { ...node, path, children } : node;
  };
  let changed = false;
  const out = nodes.map((node) => { const next = visit(node); if (next !== node) changed = true; return next; });
  return changed ? out : nodes;
}

/** `nodes` with `node` put at `placement` of `target`, as a child of the same owner. */
function place(nodes: N[], node: N, target: N, placement: Placement): N[] {
  const found = chain(nodes, nodeKey(target));
  if (!found) throw new Error("The outline changed.");
  const at = found[found.length - 1];
  if (found.length === 1 && placement !== "inside") {
    // A named item among the top-level nodes.
    const copy = nodes.slice();
    copy.splice(copy.indexOf(at) + (placement === "after" ? 1 : 0), 0, node);
    return copy;
  }
  let owner: N, index: number;
  if (placement === "inside") {
    owner = at;
    // At the end of the list the item goes into, before lists shown after it.
    const suffix = at.kind === "test" ? ["flows"] : at.kind === "if" ? ["then"] : at.kind === "once" ? [] : ["steps"];
    const list = [...owner.path, ...suffix].join("/");
    const mine = (child: N) => (child.file ?? "") === (owner.file ?? "") && owner.path.every((s, i) => child.path[i] === s);
    let last = -1;
    owner.children.forEach((child, i) => { if (mine(child) && listOf(child).join("/") === list) last = i; });
    const later = owner.children.findIndex((child) => mine(child) && rank(listOf(child).slice(owner.path.length)) > rank(suffix));
    index = last >= 0 ? last + 1 : later >= 0 ? later : owner.children.length;
  } else {
    owner = found[found.length - 2];
    index = owner.children.indexOf(at) + (placement === "after" ? 1 : 0);
  }
  const children = owner.children.slice();
  children.splice(index, 0, node);
  return replace(nodes, found.slice(0, found.indexOf(owner) + 1), { ...owner, children });
}

/** The tree after `moveNode` moved `source` to `placement` of `target`; `path` is where the
 * source is now (what `moveNode` returns). */
export function moveInOutline(nodes: N[], source: N, target: N, placement: Placement, path: string[]): N[] {
  const found = chain(nodes, nodeKey(source));
  if (!found) throw new Error("The outline changed.");
  const node = found[found.length - 1];
  let out = replace(nodes, found, null);
  if (NAMED.has(node.kind) && found.length === 1) return place(out, node, target, placement);
  const file = node.file ?? "";
  const moved = rebase(node, node.path, path);
  out = place(out, moved, target, placement);
  out = shift(out, file, listOf(node), indexOf(node.path, node.kind) + 1, -1, moved);
  return shift(out, file, listOf(moved), indexOf(path, node.kind), 1, moved);
}

/** The tree after `removeNode` took `node` out. */
export function removeFromOutline(nodes: N[], node: N): N[] {
  const found = chain(nodes, nodeKey(node));
  if (!found) throw new Error("The outline changed.");
  const out = replace(nodes, found, null);
  if (found.length === 1) return out;
  return shift(out, node.file ?? "", listOf(node), indexOf(node.path, node.kind) + 1, -1, null);
}

/** The tree after `duplicateNode` put a copy of `node` right after it, at `path`. */
export function duplicateInOutline(nodes: N[], node: N, path: string[]): N[] {
  const original = chain(nodes, nodeKey(node))?.at(-1);
  if (!original) throw new Error("The outline changed.");
  const copy = rebase(original, original.path, path, true);
  return shift(place(nodes, copy, original, "after"), node.file ?? "", listOf(copy), indexOf(path, node.kind), 1, copy);
}

/** The tree after `insertNode` added a new step (`node`: its kind, label and detail) at `path`,
 * at `placement` of `target`. */
export function insertInOutline(nodes: N[], node: Pick<N, "kind" | "label" | "detail">, target: N, placement: Placement, path: string[]): N[] {
  const at = chain(nodes, nodeKey(target))?.at(-1);
  if (!at) throw new Error("The outline changed.");
  const fresh: N = { ...node, path, line: at.line, children: [] };
  if (at.file) fresh.file = at.file;
  // "Inside" a step that holds no steps adds after it.
  if (placement === "inside" && equalPaths(listOf(fresh), listOf(at))) placement = "after";
  return shift(place(nodes, fresh, at, placement),at.file ?? "", listOf(fresh), indexOf(path, node.kind), 1, fresh);
}

/** The tree after `toggleEnabled` enabled or disabled `node`. */
export function toggleInOutline(nodes: N[], node: N): N[] {
  const found = chain(nodes, nodeKey(node));
  if (!found) throw new Error("The outline changed.");
  const at = found[found.length - 1];
  return replace(nodes, found, { ...at, disabled: !at.disabled });
}

/** The node at `key`, or null. */
export function findInOutline(nodes: N[], key: string): N | null {
  return chain(nodes, key)?.at(-1) ?? null;
}

let nextUid = 1;
const sameNode = (a: N, b: N) => a.kind === b.kind && a.label === b.label && a.detail === b.detail && a.line === b.line && !!a.disabled === !!b.disabled
  && (a.file ?? "") === (b.file ?? "") && (a.section ?? "") === (b.section ?? "") && equalPaths(a.path, b.path)
  // A TypeScript item carries its place in the text it was read from: an item of an older text
  // cannot be edited, so it is never kept.
  && (a as { source?: { revision?: string } }).source?.revision === (b as { source?: { revision?: string } }).source?.revision;

/** The checked tree `next`, with every node equal to the one shown at its place (`prev`)
 * replaced by that one, so the explorer redraws only what changed. Nodes keep a `uid` from
 * check to check: the explorer's rows (and whether they are expanded) follow it. */
export function reconcile(prev: N[], next: N[], remembered: N[] = []): N[] {
  const shown = new Map<string, N>();
  const index = (nodes: N[]) => { for (const node of nodes) { shown.set(nodeKey(node), node); index(node.children); } };
  index(prev);
  // A check that could not read a file shows none of its items: when they come back they get
  // the uids they had before (`remembered`, see `outlineMemory`), so their rows stay expanded
  // across a passing YAML error.
  const present = itemFiles(prev);
  index(remembered.filter((node) => !present.has(node.file ?? "")));
  const visit = (node: N): N => {
    const old = shown.get(nodeKey(node));
    const children = node.children.map(visit);
    if (old && old.uid !== undefined && sameNode(old, node) && children.length === old.children.length && children.every((child, i) => child === old.children[i])) return old;
    return { ...node, children, uid: old?.uid ?? nextUid++ };
  };
  const out = next.map(visit);
  return out.length === prev.length && out.every((node, i) => node === prev[i]) ? prev : out;
}

/** Whether an outline has items of the plan (not only the files beside it). */
export const hasItems = (nodes: N[]) => nodes.some((node) => node.kind !== "file" && node.kind !== "folder");
/** The files that have items in an outline (top-level nodes; '' is the plan file). */
const itemFiles = (nodes: N[]) => new Set(nodes.filter((node) => node.kind !== "file" && node.kind !== "folder").map((node) => node.file ?? ""));

/** The top-level items last shown per file: those of `outline`, and for a file that has none in
 * it (a check could not read it) those remembered before. For `reconcile`. */
export function outlineMemory(remembered: N[], outline: N[]): N[] {
  const present = itemFiles(outline);
  return [...outline.filter((node) => node.kind !== "file" && node.kind !== "folder"), ...remembered.filter((node) => !present.has(node.file ?? ""))];
}

/** The uids of every node in the trees. */
export function uidsOf(...trees: N[][]): Set<number> {
  const out = new Set<number>();
  const visit = (nodes: N[]) => { for (const node of nodes) { if (node.uid !== undefined) out.add(node.uid); visit(node.children); } };
  for (const tree of trees) visit(tree);
  return out;
}

/** Whether two trees hold the same items at the same places in the same order (labels and
 * lines aside): what a tree changed here must get right. */
export function sameShape(a: N[], b: N[]): boolean {
  return a.length === b.length && a.every((node, i) => node.kind === b[i].kind && (node.file ?? "") === (b[i].file ?? "") && equalPaths(node.path, b[i].path) && !!node.disabled === !!b[i].disabled && sameShape(node.children, b[i].children));
}
