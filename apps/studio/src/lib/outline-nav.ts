// The keyboard model of the plan explorer: the rows that are visible (section headings and the
// open parts of their trees), what an arrow key does on a row, and which row takes over when
// one is deleted. Pure, so the component only keeps the cursor and draws.
import { nodeKey, type OutlineNode } from "./backend.ts";

/** The explorer's sections, in the order they are shown; `add` is the kind a heading's + adds. */
export const SECTIONS: { id: string; label: string; add?: string }[] = [
  { id: "tests", label: "Tests", add: "test" },
  { id: "profiles", label: "Profiles", add: "profile" },
  { id: "shared", label: "Shared" },
  { id: "flows", label: "Flows", add: "flow" },
  { id: "files", label: "Files" },
];

/** One visible row: a section heading (`node` null) or an element. */
export type Row = {
  /** `section:<id>` for a heading, else the element's key. */
  id: string;
  node: OutlineNode | null;
  /** Level inside its section; -1 for the heading. */
  depth: number;
  /** Index of the row it hangs under, -1 for a heading. */
  parent: number;
  /** Whether it is open; null for a row that cannot open. */
  open: boolean | null;
};

export type SectionRows = { id: string; nodes: OutlineNode[] };
export type RowEnv = {
  key: (node: OutlineNode) => string;
  isOpen: (node: OutlineNode, depth: number) => boolean;
  sectionOpen: (id: string) => boolean;
};

export const sectionRowId = (id: string) => `section:${id}`;

/** The rows to show, top to bottom: collapsed sections and nodes hide what is inside them. */
export function visibleRows(sections: SectionRows[], env: RowEnv): Row[] {
  const rows: Row[] = [];
  const visit = (items: OutlineNode[], depth: number, parent: number) => {
    for (const node of items) {
      const children = shownChildren(node);
      const open = children.length ? env.isOpen(node, depth) : null;
      const index = rows.push({ id: env.key(node), node, depth, parent, open }) - 1;
      if (open) visit(children, depth + 1, index);
    }
  };
  for (const section of sections) {
    const open = section.nodes.length ? env.sectionOpen(section.id) : null;
    const index = rows.push({ id: sectionRowId(section.id), node: null, depth: -1, parent: -1, open }) - 1;
    if (open) visit(section.nodes, 0, index);
  }
  return rows;
}

export type KeyAction = { type: "move"; to: number } | { type: "open"; id: string } | { type: "close"; id: string };

/** What a navigation key does with the cursor on row `index`; null when it does nothing. */
export function keyAction(rows: Row[], index: number, key: string): KeyAction | null {
  if (!rows.length) return null;
  const last = rows.length - 1;
  const move = (to: number): KeyAction | null => { const clamped = Math.max(0, Math.min(last, to)); return clamped === index ? null : { type: "move", to: clamped }; };
  if (key === "Home") return move(0);
  if (key === "End") return move(last);
  if (index < 0 || index > last) return move(0);
  const row = rows[index];
  if (key === "ArrowDown") return move(index + 1);
  if (key === "ArrowUp") return move(index - 1);
  if (key === "ArrowRight") {
    if (row.open === false) return { type: "open", id: row.id };
    if (row.open === true && rows[index + 1]?.parent === index) return { type: "move", to: index + 1 };
    return null;
  }
  if (key === "ArrowLeft") {
    if (row.open === true) return { type: "close", id: row.id };
    return row.parent >= 0 ? { type: "move", to: row.parent } : null;
  }
  return null;
}

/** The row to put the cursor on after the element at `index` of `before` (and what is inside
 * it) is gone, as an index into `after`: its next sibling, else the previous one, else its
 * parent. Rows before the removed ones are unchanged, and the next sibling moves into the
 * removed row's place. -1 when nothing is left. */
export function rowAfterRemove(before: Row[], index: number, after: Row[]): number {
  const row = before[index];
  if (!row || !after.length) return -1;
  let end = index + 1;
  while (end < before.length && before[end].depth > row.depth) end++;
  let target = index;
  if (!(before[end] && before[end].depth === row.depth)) {
    // Going back, rows deeper than this one are inside the previous sibling.
    target = index - 1;
    while (target >= 0 && before[target].depth > row.depth) target--;
  }
  return Math.max(0, Math.min(after.length - 1, target));
}

const NO_ROWS: OutlineNode[] = [];
/** The rows the explorer shows under a node. A test is a leaf: the test editor lists and edits
 * its flow entries, which stay in the outline for search, flags and the YAML. */
export const shownChildren = (node: OutlineNode): OutlineNode[] => node.kind === "test" ? NO_ROWS : node.children;

/** The key of the explorer row that stands for `node`: a flow entry of a test is shown by its test. */
export function explorerKey(node: OutlineNode): string {
  return node.kind === "workload" ? nodeKey({ file: node.file, path: node.path.slice(0, 2) }) : nodeKey(node);
}

/** What an undo shortcut pressed in the explorer asks for: ⌘Z / Ctrl+Z undo, ⇧⌘Z /
 * Ctrl+Shift+Z and Ctrl+Y (Windows, Linux) redo; null for any other key. */
export function undoKey(event: { key: string; metaKey: boolean; ctrlKey: boolean; shiftKey: boolean; altKey: boolean }): "undo" | "redo" | null {
  if (event.altKey || !(event.metaKey || event.ctrlKey)) return null;
  const key = event.key.toLowerCase();
  if (key === "z") return event.shiftKey ? "redo" : "undo";
  if (key === "y" && event.ctrlKey && !event.metaKey && !event.shiftKey) return "redo";
  return null;
}

/** The explorer's cursor and the selection it follows. `committed` is the row last handed to
 * the app (or taken from it): a selection equal to it is the explorer's own and leaves the
 * cursor alone. `follow` makes the next selection move the cursor whatever it is: after a
 * move the selection is the moved element at its new place, which can have the key the
 * selection had before. */
export type Cursor = { cursor: string; committed: string; follow: boolean };

/** The cursor after the app's selection became `selected`. */
export function followSelection(state: Cursor, selected: string): Cursor {
  if (!selected || (selected === state.committed && !state.follow)) return state;
  return { cursor: selected, committed: selected, follow: false };
}

/** The cursor right after a drag of the row `dragged` ended: on the dragged row until the
 * move is done (`moved`), then wherever the selection says the element went. */
export function afterDrag(state: Cursor, dragged: string, moved: boolean): Cursor {
  return { cursor: dragged, committed: state.committed, follow: moved };
}
