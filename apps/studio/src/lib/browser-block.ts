/** "Block this domain / path" from a browser request of a validation run: the pattern, and the
 *  `browser.block` list it goes in (the flow's override when it has one, else the profile's). */
import { getIn, type Json } from "./form-value.ts";
import { editList } from "./browser-settings.ts";
import { applyForm, formModel, type FormProject } from "./typescript-forms.ts";
import { typescriptOutline } from "./typescript-plan.ts";
import type { OutlineNode } from "./backend.ts";
export { blockPattern, type BlockScope } from "./block-pattern.ts";

const flowName = (flowId: string | null | undefined) => flowId?.split("#").at(-1) ?? "";
const all = (nodes: OutlineNode[]): OutlineNode[] => nodes.flatMap((n) => [n, ...all(n.children)]);

/** The flow's own `overrides.browser.block`, which replaces the profile's: whether the flow has
 *  one, and the profile it validates with (its `profile`, if it names one). */
export function flowBlockSettings(text: string, file: string, flowId: string | null | undefined): { node: OutlineNode | null; overrides: boolean; profile: string | null } {
  const flows = typescriptOutline(text, file).outline.filter((n) => n.kind === "flow");
  const node = flows.find((n) => n.detail === flowName(flowId)) ?? (flows.length === 1 ? flows[0] : null);
  const model = node && formModel(text, node);
  if (!node || !model) return { node: null, overrides: false, profile: null };
  const fields = getIn(model.data, model.path);
  const profile = getIn(fields, ["profile"]);
  return { node, overrides: getIn(fields, ["overrides", "browser", "block"]) !== undefined, profile: typeof profile === "string" ? profile : null };
}

/** The profile a flow validates with: the one it names, else the default, else the only one. */
export function validationProfile(config: string, named: string | null): OutlineNode | null {
  const profiles = all(typescriptOutline(config, "").outline).filter((n) => n.kind === "profile");
  if (named !== null) return profiles.find((n) => n.label === named) ?? null;
  return profiles.find((n) => n.detail === "default") ?? (profiles.length === 1 ? profiles[0] : null);
}

/** `text` with `pattern` appended to the `browser.block` list of the profile or flow at `node`,
 *  or unchanged when the list has it already. Throws when the list is written as code. */
export function addBrowserBlock(text: string, node: OutlineNode, pattern: string, project: FormProject = {}): string {
  const model = formModel(text, node, project);
  if (!model || (node.kind !== "profile" && node.kind !== "flow")) throw new Error(`The ${node.kind} is written as code. Add \`${pattern}\` to its \`browser.block\` in the code view.`);
  const flow = node.kind === "flow";
  const base = flow ? [...model.path, "overrides", "browser"] : [...model.path, "browser"];
  const root = flow ? [...model.path, "overrides"] : base;
  const list = getIn(model.data, [...base, "block"]);
  // A pattern made from a URL has no `${`, so a code entry never equals it.
  if (Array.isArray(list) && list.includes(pattern)) return text;
  const next: Json = editList(model.data, base, ["block"], { type: "add", value: pattern }, root, flow);
  return applyForm(text, text, node, next, project);
}
