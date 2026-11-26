// What is left of the New Project starter after an import: its example flow `Main`
// (flows/main.ts) and its default profile `local`, each only while it is exactly as the starter
// wrote it, so removing it loses nothing of the user's.

import starter from "../../../../packages/breaktest/templates/starter.json" with { type: "json" };
import type { OutlineNode } from "./backend.ts";
import { typescriptOutline, type TypeScriptNode } from "./typescript-plan.ts";

export const STARTER_FLOW_FILE = "flows/main.ts";

/** Text without its layout: what tells an unchanged element from a changed one. */
const shape = (text: string) => text.replace(/\s+/g, "").replace(/,([}\]])/g, "$1");
const span = (text: string, node: TypeScriptNode) => text.slice(node.source.start, node.source.end);

let profiles: string[] | undefined;
/** The starter's `local` profile as written, and as an import of a recording leaves it: without
 * its address, which the recording brings its own of. */
function starterProfiles(): string[] {
  if (profiles) return profiles;
  const config = starter.config.replace("__NAME__", '"Starter"');
  const local = typescriptOutline(config, "").outline.find((n) => n.kind === "profile" && n.label === "local") as TypeScriptNode | undefined;
  if (!local) return (profiles = []);
  const whole = shape(span(config, local));
  return (profiles = [whole, whole.replace(/http:\{baseUrl:"http:\/\/localhost"\},?/, "").replace(/,}/g, "}")]);
}

/** The starter's example flow and default profile, where the project still has them unchanged.
 * `sources` are the project's files by path, the configuration under "". */
export function starterLeftovers(sources: Record<string, string>, outline: OutlineNode[]): TypeScriptNode[] {
  const found: TypeScriptNode[] = [];
  const flow = outline.find((n) => n.kind === "flow" && n.file === STARTER_FLOW_FILE) as TypeScriptNode | undefined;
  if (flow?.source && sources[STARTER_FLOW_FILE] === starter.flow) found.push(flow);
  const local = outline.find((n) => n.kind === "profile" && n.label === "local" && !n.file) as TypeScriptNode | undefined;
  if (local?.source && sources[""] !== undefined && starterProfiles().includes(shape(span(sources[""], local)))) found.push(local);
  return found;
}
