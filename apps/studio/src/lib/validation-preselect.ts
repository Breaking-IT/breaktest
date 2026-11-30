// Which flow the validation is for when it comes forward: the flow the user is on in the
// explorer or the code editor, unless they picked a target in the validation's dropdown and
// have not moved to another flow since. Pure, so the rule is tested without the app.
import { nodeKey, type OutlineNode } from "./backend.ts";

/** A flow node's id as validate takes it: `flows/shop.ts#default`. */
const flowId = (node: OutlineNode) => node.detail;

/** The flow `node` is part of: itself when it is a flow, else the flow it is inside in `tree`
 * (a transaction or request of a flow, also one of a function the flow calls). Null for
 * anything else: a test, a profile, a shared function on its own, a file. */
export function flowOfNode(tree: OutlineNode[], node: OutlineNode | null): string | null {
  if (!node) return null;
  if (node.kind === "flow") return flowId(node);
  const key = nodeKey(node);
  const visit = (nodes: OutlineNode[], flow: string | null): string | null | undefined => {
    for (const n of nodes) {
      const inside = n.kind === "flow" ? flowId(n) : flow;
      if (n === node || nodeKey(n) === key) return inside;
      const found = visit(n.children, inside);
      if (found !== undefined) return found;
    }
    return undefined;
  };
  return visit(tree, null) ?? null;
}

/** The place in `text` of the editor's position `at`, which counts a CRLF as one character. */
export function sourceOffset(text: string, at: number): number {
  if (!text.includes("\r\n")) return at;
  let offset = 0;
  for (let seen = 0; offset < text.length && seen < at; seen++) offset += text.startsWith("\r\n", offset) ? 2 : 1;
  return offset;
}

/** The flow of `file` (relative to the project, "" for the configuration) that the code
 * editor's cursor at `offset` (in the file's text) is on: the flow whose statement holds it,
 * or the file's only flow. Null when the file has several and the cursor is in none of them. */
export function flowAt(outline: OutlineNode[], file: string, offset: number | null): string | null {
  const flows = outline.filter((n) => n.kind === "flow" && (n.file ?? "") === file);
  if (offset !== null) {
    const holding = flows.find((n) => {
      const span = (n as OutlineNode & { source?: { start: number; end: number } }).source;
      return !!span && span.start <= offset && offset <= span.end;
    });
    if (holding) return flowId(holding);
  }
  return flows.length === 1 ? flowId(flows[0]) : null;
}

/** A target the user chose in the validation's dropdown, and the flow they were on then. */
export type TargetPick = { target: string; context: string | null } | null;

/** The target when the validation is opened or brought forward, given what it is (`choice`),
 * the last explicit pick, and the flow the user is on now (`context`): that flow, unless the
 * user picked a target since they came to it (the pick stays until they are on another flow).
 * Without a flow to go by, or with one validate does not know, the target stays. */
export function preselect(choice: string, pick: TargetPick, context: string | null, flows: string[]): { choice: string; pick: TargetPick } {
  if (context === null || !flows.includes(context)) return { choice, pick };
  if (pick && pick.context === context) return { choice: pick.target, pick };
  return { choice: context, pick: null };
}
