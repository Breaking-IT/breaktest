// What the plan explorer shows of the outline: the outline of a project as it is drawn, in one
// of two views. "Steps" (the default) puts forward what Studio models and edits with forms: the
// samplers and the steps around them (transactions, pauses, loops and ifs that hold samplers,
// …). Code that holds none of those becomes one quiet row per run of statements, and the
// wrappers that are only code (a try's body and catch, a block, a switch, a helper function
// called from another one) give way to the steps inside them, which say where they are
// written. "All code" shows every statement, gathering consecutive code into a row.
//
// Rows stay the outline's own nodes (with their paths, so selection, moves and edits work on
// them as before); only the rows that gather code and the copies that carry a breadcrumb are
// new objects.
import type { OutlineNode } from "./backend.ts";
import { movable } from "./outline-rules.ts";

export type OutlineMode = "steps" | "code";
/** The kind of the row that gathers code. */
export const CODE_ROW = "customCode";

/** The kinds that are only code unless steps are written inside them. */
const CODE_KINDS = new Set(["code", "call", "group", "if", "repeat", CODE_ROW]);
/** Kinds whose children are shown as written in both views. */
const AS_WRITTEN = new Set(["request", "test"]);

const stepsCache = new WeakMap<OutlineNode, boolean>();
/** Whether a node is, or holds, a step the explorer models: anything that is not plain code. */
export function hasSteps(node: OutlineNode): boolean {
  let found = stepsCache.get(node);
  if (found === undefined) {
    found = !CODE_KINDS.has(node.kind) || node.children.some(hasSteps);
    stepsCache.set(node, found);
  }
  return found;
}

/** The explorer's tree of `nodes` in `mode`. */
export function outlineView(nodes: OutlineNode[], mode: OutlineMode): OutlineNode[] {
  return nodes.map(mode === "code" ? groupCode : focus);
}

/** The row that gathers consecutive code, named after its first statement. */
function codeRow(items: OutlineNode[], quiet: boolean): OutlineNode {
  const first = items[0];
  return { kind: CODE_ROW, label: quiet ? first.label : "Custom code", file: first.file, detail: "", line: first.line, path: [...first.path, "@code"], children: items, ...(quiet ? { quiet: true } : {}) };
}

/** "All code": every statement, consecutive code gathered into a "Custom code" row. A call of
 *  one of the project's functions that has steps is a step of its own, shown as what the
 *  function is. */
function groupCode(node: OutlineNode): OutlineNode {
  if (!node.children.length) return node;
  const children: OutlineNode[] = [];
  for (const child of node.children) {
    const ownStep = child.kind === "call" && child.children.length > 0;
    if (["code", "call"].includes(child.kind) && !ownStep && !child.disabled && node.kind !== "request") {
      const last = children.at(-1);
      if (last?.kind === CODE_ROW) last.children.push(groupCode(child));
      else children.push(codeRow([groupCode(child)], false));
    } else children.push(groupCode(child));
  }
  return { ...node, children };
}

// --- "Steps".

/** A node with its children arranged for the steps view. */
function focus(node: OutlineNode): OutlineNode {
  if (!node.children.length || AS_WRITTEN.has(node.kind)) return node;
  // An if without else is shown with what its then holds.
  const lone = node.kind === "if" && node.children.length === 1 && node.children[0].kind === "group";
  return { ...node, children: arrange(lone ? node.children[0].children : node.children, lone ? node.children[0] : node) };
}

/** What a group adds to the breadcrumb of the steps that leave it; null for nothing. */
function crumbOf(group: OutlineNode): string | null {
  if (["Try", "Scope", "Then"].includes(group.label)) return null;
  if (group.label === "Body") return "try";
  return group.label.charAt(0).toLowerCase() + group.label.slice(1);
}

/** One entry of a list of rows: code to gather, or a row (with where it is written, when it
 *  left the wrappers around it). */
type Entry = { code: OutlineNode } | { row: OutlineNode; via: string[] };

/** The children of `parent` as rows: runs of code gathered, wrappers opened. */
const arrange = (children: OutlineNode[], parent: OutlineNode): OutlineNode[] => rowsOf(children.flatMap((child) => entries(child, parent, [])));

function rowsOf(list: Entry[]): OutlineNode[] {
  const rows: OutlineNode[] = [];
  let run: OutlineNode[] = [];
  const flush = () => {
    if (!run.length) return;
    // One plain statement is shown as itself, quietly; more, or one with code inside, are gathered.
    rows.push(run.length === 1 && !run[0].children.length ? { ...run[0], quiet: true } : codeRow(run, true));
    run = [];
  };
  for (const entry of list) {
    if ("code" in entry) { run.push(entry.code); continue; }
    flush();
    rows.push(entry.via.length ? { ...entry.row, via: entry.via } : entry.row);
  }
  flush();
  return rows;
}

/** What a child of `parent` adds to its rows. */
function entries(child: OutlineNode, parent: OutlineNode, via: string[]): Entry[] {
  // A commented-out statement shows as itself, to be turned back on.
  if (child.disabled) return [{ row: child, via }];
  // The branches of a parallel and the then and else of an if are kept.
  if (child.kind === "group" && (parent.kind === "parallel" || parent.kind === "if")) return [{ row: focus(child), via }];
  if (!hasSteps(child)) return [{ code: child }];
  if (child.kind === "group") {
    const crumb = crumbOf(child);
    const inner = crumb ? [...via, crumb] : via;
    return child.children.flatMap((grandchild) => entries(grandchild, child, inner));
  }
  if (child.kind === "call") {
    // A function called from another function, with one step in it, is shown as that step.
    // A call that is a step of a flow stays: it is what moves, and what is removed.
    const inner = child.children.flatMap((grandchild) => entries(grandchild, child, []));
    const steps = inner.filter((entry): entry is Extract<Entry, { row: OutlineNode }> => "row" in entry);
    if (steps.length === 1 && !movable(child)) return [{ row: steps[0].row, via: [...via, child.label, ...steps[0].via] }];
    return [{ row: { ...child, children: rowsOf(inner) }, via }];
  }
  return [{ row: focus(child), via }];
}
