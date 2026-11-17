// The substantial-recording Studio gate, static part: what Studio's own outline and edit
// functions do with a real generated TypeScript flow file. Prints JSON; never runs the flow.
//   node --experimental-strip-types tests/gate/typescript-gate.ts <file.ts>
import { readFileSync } from "node:fs";
import type { OutlineNode } from "../../src/lib/backend.ts";
import {
  typescriptOutline, editTypeScriptProperty, moveTypeScriptStatement, addTypeScriptResponseRule, replaceTypeScriptNode, spanOf,
} from "../../src/lib/typescript-plan.ts";

const file = process.argv[2];
if (!file) { console.error("usage: typescript-gate.ts <file.ts>"); process.exit(2); }
const text = readFileSync(file, "utf8");
type Node = OutlineNode & { rec?: string };

const timed = <T>(run: () => T): [T, number] => { const t = performance.now(); const value = run(); return [value, Math.round(performance.now() - t)]; };
const tally = (errors: string[]) => Object.entries(errors.reduce<Record<string, number>>((all, e) => { all[e] = (all[e] ?? 0) + 1; return all; }, {})).sort((a, b) => b[1] - a[1]);

const [checked, outlineMs] = timed(() => typescriptOutline(text, file));
const kinds: Record<string, number> = {};
const requests: { node: Node; parent: Node | null; siblings: Node[] }[] = [];
const walk = (nodes: Node[], parent: Node | null) => {
  for (const node of nodes) {
    kinds[node.kind] = (kinds[node.kind] ?? 0) + 1;
    if (node.kind === "request") requests.push({ node, parent, siblings: nodes });
    walk(node.children as Node[], node);
  }
};
walk(checked.outline as Node[], null);

// What a user sees in the explorer: is each request a direct child of a transaction, branch or
// flow, or is it buried in a generated scope?
const parents: Record<string, number> = {};
for (const { parent } of requests) { const key = parent ? `${parent.kind}:${parent.label.replace(/\d+/g, "N")}` : "top"; parents[key] = (parents[key] ?? 0) + 1; }

// Rename every request (the simplest form edit).
const renameErrors: string[] = [];
const [, renameMs] = timed(() => { for (const { node } of requests) try { editTypeScriptProperty(text, text, node, "name", JSON.stringify("Renamed")); } catch (e) { renameErrors.push(String(e)); } });

// Move every request one place up among what the explorer shows as its siblings.
const moveErrors: string[] = []; let moveTried = 0, alone = 0;
const sample = requests.filter((_, i) => i % Math.max(1, Math.floor(requests.length / 60)) === 0);
for (const { node, siblings } of sample) {
  const at = siblings.indexOf(node), other = siblings[at - 1] ?? siblings[at + 1];
  if (!other) { alone++; continue; }
  moveTried++;
  try { moveTypeScriptStatement(text, text, node, other, at > 0 ? "before" : "after"); } catch (e) { moveErrors.push(String(e)); }
}

// Add a check and an extractor from a recorded response.
const ruleErrors: string[] = [];
for (const { node } of sample) for (const addition of [
  { kind: "assert" as const, value: { status: 200 }, label: "status check" },
  { kind: "extract" as const, name: "token", value: { jsonpath: "$.token" }, label: "extractor" },
]) try { addTypeScriptResponseRule(text, text, node, addition as never); } catch (e) { ruleErrors.push(String(e)); }

// A stale form must be refused.
let staleRefused = false;
try { editTypeScriptProperty(text + "\n", text, requests[0].node, "name", '"x"'); } catch { staleRefused = true; }

// Comments around an edited request stay.
let commentKept: boolean | null = null;
if (requests.length > 1) {
  const target = requests[1].node, at = spanOf(target).start;
  const marked = text.slice(0, at) + "/* keep me */ " + text.slice(at);
  const again = (function find(nodes: Node[]): Node | null { for (const n of nodes) { if (n.kind === "request" && n.label === target.label) return n; const inner = find(n.children as Node[]); if (inner) return inner; } return null; })(typescriptOutline(marked, file).outline as Node[]);
  commentKept = again ? editTypeScriptProperty(marked, marked, again, "name", '"Renamed"').includes("/* keep me */") : null;
}

// Replacing a node with itself must be a no-op.
let replaceSame: boolean | string = false;
try { replaceSame = replaceTypeScriptNode(text, text, requests[0].node, text.slice(spanOf(requests[0].node).start, spanOf(requests[0].node).end)) === text; } catch (e) { replaceSame = String(e); }

const lines = text.split("\n"), lengths = lines.map((l) => l.length).sort((a, b) => a - b);
console.log(JSON.stringify({
  file, bytes: text.length, lines: lines.length,
  lineLength: { median: lengths[lengths.length >> 1], p90: lengths[Math.floor(lengths.length * 0.9)], max: lengths.at(-1), over200: lengths.filter((l) => l > 200).length },
  outlineMs, diagnostics: checked.diagnostics.length, kinds,
  requests: { total: requests.length, withRecording: requests.filter((r) => r.node.rec).length, unnamed: requests.filter((r) => /^(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS|REQUEST) /.test(r.node.label)).length, parents },
  rename: { tried: requests.length, failed: renameErrors.length, ms: renameMs, errors: tally(renameErrors) },
  move: { tried: moveTried, withoutSibling: alone, failed: moveErrors.length, errors: tally(moveErrors) },
  responseRules: { tried: sample.length * 2, failed: ruleErrors.length, errors: tally(ruleErrors) },
  staleRefused, commentKept, replaceSame,
}, null, 2));
