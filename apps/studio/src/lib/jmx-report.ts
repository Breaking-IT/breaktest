// The report of a JMX opened in the Studio: notes grouped by what they say, and the step in
// the converted plan that each note is about.

import type { ImportNote, ImportReport, OutlineNode } from "./backend";

export type NoteGroup = { element: string; reason: string; notes: ImportNote[] };

/** Notes with the same element type and reason together, the largest group first. */
export function groupNotes(notes: ImportNote[]): NoteGroup[] {
  const groups = new Map<string, NoteGroup>();
  for (const note of notes) {
    const key = `${note.element}\u0000${note.reason}`;
    const group = groups.get(key) ?? { element: note.element, reason: note.reason, notes: [] };
    group.notes.push(note);
    groups.set(key, group);
  }
  return [...groups.values()].sort((a, b) => b.notes.length - a.notes.length);
}

/** The names in a note's path below the test plan: thread group, controllers, sampler, element. */
export function noteNames(path: string): string[] {
  return path.split(" / ").slice(1).filter((name) => name.trim() !== "");
}

/**
 * The outline node a note is about. JMeter names become step labels, so the deepest name
 * that labels a step wins (an assertion's own name usually does not, its sampler's does).
 * When several steps carry that label, the one inside the most of the note's other names
 * is taken.
 */
export function noteTarget(outline: OutlineNode[], path: string): OutlineNode | null {
  const names = noteNames(path);
  const all: { node: OutlineNode; trail: string[] }[] = [];
  const walk = (nodes: OutlineNode[], trail: string[]) => {
    for (const node of nodes) {
      all.push({ node, trail });
      walk(node.children, [...trail, node.label]);
    }
  };
  walk(outline, []);
  for (let i = names.length - 1; i >= 0; i--) {
    const candidates = all.filter(({ node }) => node.label === names[i]);
    if (candidates.length === 0) continue;
    const above = new Set(names.slice(0, i));
    const score = (trail: string[]) => trail.filter((label) => above.has(label)).length;
    return candidates.reduce((best, next) => (score(next.trail) > score(best.trail) ? next : best)).node;
  }
  return null;
}

/** A readable name for a JMeter, NeoLoad or BreakTest element type. */
export function elementLabel(element: string): string {
  const known: Record<string, string> = {
    JSR223Sampler: "Script sampler", JSR223PreProcessor: "Script pre-processor", JSR223PostProcessor: "Script post-processor", JSR223Assertion: "Script assertion",
    BeanShellSampler: "BeanShell sampler", BeanShellPreProcessor: "BeanShell pre-processor", BeanShellPostProcessor: "BeanShell post-processor", BeanShellAssertion: "BeanShell assertion",
    HTTPSamplerProxy: "HTTP request", TestAction: "Flow control action", ConstantTimer: "Timer", TransactionController: "Transaction", ParallelController: "Parallel controller",
    ModuleController: "Module controller", IfController: "If controller", LoopController: "Loop", WhileController: "While loop", ForeachController: "For each", ForkController: "Fork",
    ResponseAssertion: "Response assertion", RegexExtractor: "Regex extractor", JSONPostProcessor: "JSON extractor", CounterConfig: "Counter",
    request: "Request", if: "If condition", text: "Text", counter: "Counter",
  };
  if (known[element]) return known[element];
  const name = element.replace(/^neoload:/, "").replace(/[-_]+/g, " ").replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase().trim();
  return name ? name[0].toUpperCase() + name.slice(1) : element;
}

/** One line of the report: what it is about, and where (the path, dim). `manual` is the index
 * of a TypeScript marker in the report's `manual` list; `note` a JMX note to go to. */
export type ReportEntry = { title: string; where: string; note?: ImportNote; manual?: number; done?: boolean };
export type ReportGroup = { key: string; label: string; reason?: string; entries: ReportEntry[] };
export type ReportTabId = "todo" | "review" | "unsupported" | "leftOut" | "scripts" | "correlations";
export type ReportTab = { id: ReportTabId; label: string; hint: string; count: number; groups: ReportGroup[] };

const byCount = (groups: Map<string, ReportGroup>) => [...groups.values()].sort((a, b) => b.entries.length - a.entries.length);
function add(groups: Map<string, ReportGroup>, key: string, label: string, entry: ReportEntry, reason?: string) {
  const group = groups.get(key) ?? { key, label, reason, entries: [] };
  group.entries.push(entry);
  groups.set(key, group);
}
const lastName = (path: string) => path.split(" / ").filter((n) => n.trim()).at(-1) ?? path;
const scriptName = (reason: string) => /^translate the .*? "(.*)" \(([^,()]+), (\d+) lines?\)/.exec(reason);

/** The report in tabs, the work first: markers to translate or fix, approximations and notes to
 * review, elements not converted, elements left out (disabled), and the scripts and correlations. */
export function reportTabs(report: ImportReport, isScript: (reason: string) => boolean): ReportTab[] {
  const manual = (report.manual ?? []).map((note, i) => ({ note, i }));
  const todo = new Map<string, ReportGroup>();
  // Scripts translated since the import stay in the list, marked done, with what the agent said.
  for (const { note, i } of manual.filter(({ note }) => note.status === "todo" || note.status === "translated")) {
    const done = note.status === "translated";
    const script = isScript(note.reason) ? scriptName(note.reason) : null;
    if (script) add(todo, "scripts", "Scripts to translate", { title: `"${script[1]}" · ${script[2]}, ${script[3]} line${script[3] === "1" ? "" : "s"}`, where: note.path, manual: i, done });
    else {
      // A value the plan check rejected: "fix `flows.x.steps[0].request.url`: why".
      const fix = /^fix `([^`]+)`: ([\s\S]*)$/.exec(note.reason);
      if (fix) add(todo, "fix", "Values to fix", { title: fix[2], where: fix[1], manual: i, done });
      else add(todo, `e:${note.element}`, elementLabel(note.element), { title: note.reason, where: note.path, manual: i, done });
    }
  }
  const review = new Map<string, ReportGroup>();
  // A script not translated is in "To do" with its marker; the converter's own note on it is not repeated.
  const scriptsTodo = todo.has("scripts");
  for (const group of groupNotes(report.review.filter((n) => !(scriptsTodo && n.reason.startsWith("the script is not translated")))))
    for (const note of group.notes) add(review, `${group.element}\u0000${group.reason}`, elementLabel(group.element), { title: lastName(note.path), where: note.path, note }, group.reason);
  for (const { note, i } of manual.filter(({ note }) => note.status === "approximated"))
    add(review, `a:${note.element}`, `${elementLabel(note.element)} · approximated`, { title: note.reason, where: note.path, manual: i });
  const unsupported = new Map<string, ReportGroup>();
  for (const group of groupNotes(report.unsupported))
    for (const note of group.notes) add(unsupported, `${group.element}\u0000${group.reason}`, elementLabel(group.element), { title: lastName(note.path), where: note.path, note }, group.reason);
  const leftOut = new Map<string, ReportGroup>();
  for (const { note, i } of manual.filter(({ note }) => note.status === "leftOut")) {
    const disabled = note.reason.endsWith(", disabled");
    const title = note.reason.replace(new RegExp(`^${note.element.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} `), "").replace(/, disabled$/, "");
    add(leftOut, `${note.element}\u0000${disabled}`, elementLabel(note.element), { title, where: note.path, manual: i }, disabled ? "disabled in the original" : undefined);
  }
  const translated = manual.filter(({ note }) => note.status === "translated").length;
  const count = (groups: Map<string, ReportGroup>) => [...groups.values()].reduce((n, g) => n + g.entries.filter((e) => !e.done).length, 0);
  return [
    { id: "todo", label: "To do", hint: `Marked in the code with a TODO(bt import) comment: the test does not do what the original did until these are done.${translated ? ` ${translated} translated already.` : ""}`, count: count(todo), groups: byCount(todo) },
    { id: "review", label: "Review", hint: "Converted, but not quite as the original: check these behave as intended. Markers in the code say REVIEW(bt import).", count: count(review), groups: byCount(review) },
    { id: "unsupported", label: "Not converted", hint: "Elements with no BreakTest counterpart: they are not in the test.", count: count(unsupported), groups: byCount(unsupported) },
    { id: "leftOut", label: "Left out", hint: "Disabled elements of the original, kept out of the test.", count: count(leftOut), groups: byCount(leftOut) },
    { id: "scripts", label: "Scripts", hint: "The original scripts, saved in the project under scripts/.", count: report.scripts.length, groups: [] },
    { id: "correlations", label: "Correlated", hint: "Values the recording showed come from an earlier response, extracted and reused.", count: report.correlations?.length ?? 0, groups: [] },
  ];
}
