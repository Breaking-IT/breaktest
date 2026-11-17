// The check's tree merged into the one the explorer shows, so that only rows that changed are
// drawn again, and rows keep their identity (and whether they are expanded) from check to check.
import { nodeKey, type OutlineNode } from "./backend.ts";

type N = OutlineNode;

const equalPaths = (a: string[], b: string[]) => a.length === b.length && a.every((s, i) => s === b[i]);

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
  // across a passing syntax error.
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
