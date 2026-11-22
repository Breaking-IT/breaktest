// Flags: temporary marks on the plan explorer's elements that match a pattern. They change
// nothing in the plan and are never written to its files. Multiple patterns can be active.
import type { Recorded } from "./recorded";
import type { Scope } from "./project-search";
import type { OutlineNode } from "./backend";

/** As `nodeKey` in backend.ts, which this module does not load so it runs under the tests. */
const nodeKey = (node: { file?: string; path: string[] }) => (node.file ? `${node.file}:` : "") + node.path.join("/");

/** What a flag matches: element names, or the element's type. */
export const recordedFields = {
  requestHeaders: "Recorded request headers",
  requestBody: "Recorded request body",
  responseHeaders: "Recorded response headers",
  responseBody: "Recorded response body",
} as const;
export type RecordedField = keyof typeof recordedFields;
export type FlagSource = Scope | RecordedField;
export function isRecordedField(source: FlagSource): source is RecordedField {
  return Object.hasOwn(recordedFields, source);
}
export type FlagRecording = Pick<Recorded, "request" | "response">;
export function matchesRecording(record: FlagRecording, fields: RecordedField[], re: RegExp): boolean {
  const test = (value: string) => { re.lastIndex = 0; return re.test(value); };
  return fields.some(field => {
    const side = field.startsWith("request") ? record.request : record.response;
    if (field.endsWith("Headers")) return side.headers.some(test);
    return side.body?.text !== undefined && !side.body.binary && test(side.body.text);
  });
}
export type FlagSet = { id: number; query: string; mode: "names" | "types"; sources: FlagSource[]; caseSensitive: boolean; regex: boolean; wholeWord: boolean };
export const flagSources: [FlagSource,string][] = [
    ["names","Element names"], ["urls","Request URLs"], ["headers","Header values"],
    ["parameters","Query parameter values"], ["bodies","Request bodies"], ["all","Source text"], ...Object.entries(recordedFields) as [FlagSource,string][],
  ];

export function newFlag(sets: FlagSet[]): FlagSet {
  const id = Math.max(0, ...sets.map((s) => s.id)) + 1;
  return { id, query: "", mode: "names", sources: flagSources.map(([key]) => key), caseSensitive: false, regex: false, wholeWord: false };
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
    const selected = new Set(set.query.split(","));
    return all.filter(n => n.kind === "request" && (
      (selected.has("assertions") && n.hasAssertions) || (selected.has("extractors") && n.hasExtractors)
    )).map(nodeKey);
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
    const colors = [...new Set(lookup.filter((s) => s.keys.has(key)).map((s) => s.color))];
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

/** The explorer order of every node key. */
export const explorerOrder = (nodes: OutlineNode[]) => flatten(nodes).map(nodeKey);
