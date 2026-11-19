// Flags: temporary marks on the plan explorer's elements that match a pattern. They change
// nothing in the plan and are never written to its files. Several flags, each in its own
// colour, can be up at once.
import type { OutlineNode } from "./backend";

/** As `nodeKey` in backend.ts, which this module does not load so it runs under the tests. */
const nodeKey = (node: { file?: string; path: string[] }) => (node.file ? `${node.file}:` : "") + node.path.join("/");

/** What a flag matches: element names, or the element's type. */
export type FlagMode = "names" | "types" | "urls" | "headers" | "bodies" | "all";
export type FlagSet = { id: number; query: string; mode: FlagMode; caseSensitive: boolean; regex: boolean; wholeWord: boolean; color: string };
export const FLAG_COLORS = ["amber", "green", "violet", "rose", "cyan"];
export const flagColor = (name: string) => `var(--flag-${name})`;

/** A new flag in the first colour not in use yet. */
export function newFlag(sets: FlagSet[]): FlagSet {
  const id = Math.max(0, ...sets.map((s) => s.id)) + 1;
  const color = FLAG_COLORS.find((c) => !sets.some((s) => s.color === c)) ?? FLAG_COLORS[(id - 1) % FLAG_COLORS.length];
  return { id, query: "", mode: "names", caseSensitive: false, regex: false, wholeWord: false, color };
}

function flatten(nodes: OutlineNode[], out: OutlineNode[] = []): OutlineNode[] {
  for (const node of nodes) { out.push(node); flatten(node.children, out); }
  return out;
}

/** The expression a flag's text is: as written (`regex`) or literally, ignoring case unless
 * `caseSensitive`, and with `wholeWord` only where no letter, digit or `_` stands next to it. */
export function pattern(options: Pick<FlagSet, "query" | "regex" | "caseSensitive" | "wholeWord">): RegExp {
  const source = options.regex ? options.query : options.query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const flags = options.caseSensitive ? "g" : "gi";
  if (!options.wholeWord) return new RegExp(source, flags);
  // Letters of every script need the `u` flag, which rejects escapes a plain expression allows
  // (`\-`, `\:`): such an expression gets word edges by the letters of the Latin, Greek and
  // Cyrillic scripts.
  try { return new RegExp(`(?<![\\p{L}\\p{N}_])(?:${source})(?![\\p{L}\\p{N}_])`, flags + "u"); }
  catch {
    new RegExp(source, flags); // invalid either way: the expression's own error
    const word = "[A-Za-z0-9_\\u00C0-\\u024F\\u0370-\\u03FF\\u0400-\\u04FF]";
    return new RegExp(`(?<!${word})(?:${source})(?!${word})`, flags);
  }
}

/** The keys of the elements a flag matches, in explorer order. Throws on an invalid regular
 * expression. */
export function flagKeys(set: FlagSet, nodes: OutlineNode[]): string[] {
  if (!set.query.trim()) return [];
  const all = flatten(nodes).filter((n) => n.kind !== "sharedGroup");
  if (set.mode === "types") {
    const kinds = set.query.split(/[\s,|]+/).filter(Boolean).map((k) => k.toLowerCase());
    return all.filter((n) => kinds.includes(n.kind.toLowerCase())).map(nodeKey);
  }
  const re = pattern(set);
  const test = (s: string) => { re.lastIndex = 0; return re.test(s); };
  const keys = new Set(all.filter((n) => test(n.label)).map(nodeKey));
  // Explorer order, and only elements the explorer shows.
  return all.map(nodeKey).filter((key) => keys.has(key));
}

/** A row's flag marks: the colours of the flags on the element itself, and the colours of the
 * flags on elements inside it (shown subtly, so a match in a collapsed branch can be found). */
export type FlagMark = { colors: string[]; inside: string[] };
export function flagMarks(nodes: OutlineNode[], sets: { color: string; keys: string[] }[]): Record<string, FlagMark> {
  const lookup = sets.map((s) => ({ color: s.color, keys: new Set(s.keys) }));
  const marks: Record<string, FlagMark> = {};
  const visit = (node: OutlineNode): string[] => {
    const key = nodeKey(node);
    const colors = lookup.filter((s) => s.keys.has(key)).map((s) => s.color);
    const inside = [...new Set(node.children.flatMap(visit))];
    if (colors.length || inside.length) marks[key] = { colors, inside };
    return [...new Set([...colors, ...inside])];
  };
  for (const node of nodes) visit(node);
  return marks;
}

/** The flagged element to go to from `current` (a node key, or null): the next or previous one
 * in explorer order, wrapping round. `order` is every key of the explorer in order. */
export function stepFlag(order: string[], flagged: string[], current: string | null, delta: 1 | -1): string | null {
  if (!flagged.length) return null;
  const at = current ? order.indexOf(current) : -1;
  if (at < 0) return delta > 0 ? flagged[0] : flagged[flagged.length - 1];
  const positions = flagged.map((key) => order.indexOf(key));
  if (delta > 0) { const i = positions.findIndex((p) => p > at); return flagged[i < 0 ? 0 : i]; }
  let i = -1;
  positions.forEach((p, j) => { if (p < at) i = j; });
  return flagged[i < 0 ? flagged.length - 1 : i];
}

/** The kinds of element in an outline, sorted, for the "types" flag: one pass over the tree. */
export function elementKinds(nodes: OutlineNode[]): string[] {
  const kinds = new Set<string>();
  const visit = (items: OutlineNode[]) => { for (const node of items) { if (node.kind && node.kind !== "file") kinds.add(node.kind); visit(node.children); } };
  visit(nodes);
  return [...kinds].sort();
}

/** The explorer order of every node key. */
export const explorerOrder = (nodes: OutlineNode[]) => flatten(nodes).map(nodeKey);
