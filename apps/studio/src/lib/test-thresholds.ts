import { getIn } from "./form-value.ts";
import { formModel } from "./typescript-forms.ts";
import { typescriptOutline } from "./typescript-plan.ts";
import { comparisonOf, comparisons, metricLabels, type SourceRule } from "./thresholds.ts";

/** Read the same literal rules as the test editor, without executing project code. */
export function testThresholds(config: string | undefined, test: string): SourceRule[] | null {
  if (!config || !test) return null;
  const { outline, diagnostics } = typescriptOutline(config);
  const node = outline.find(n => n.kind === "test" && n.label === test);
  if (!node || diagnostics.length) return null;
  const model = formModel(config, node);
  if (!model || model.computed?.thresholds) return null;
  const rules: unknown = getIn(model.data, [...model.path, "thresholds"]) ?? [];
  if (!Array.isArray(rules)) return null;
  for (const source of rules) {
    if (!source || typeof source !== "object" || Array.isArray(source)) return null;
    const operators = [...Object.keys(comparisons), "limit"].filter(key => key in source);
    if (operators.length !== 1 || ("condition" in source && !("limit" in source))) return null;
    const rule = comparisonOf(source as SourceRule);
    if (!["request", "transaction", "test"].includes(rule.scope)
      || (rule.scope === "test") !== (rule.metric === "droppedArrivals")
      || (rule.scope === "test" && (rule.name != null || rule.transaction != null || rule.aggregation != null)) || !Object.hasOwn(metricLabels, rule.metric)
      || !Object.values(comparisons).includes(rule.condition ?? "<=")
      || !Number.isFinite(rule.limit) || rule.limit < 0 || (rule.metric === "errorPct" && rule.limit > 100)
      || !["combined", "individual"].includes(rule.aggregation ?? "combined")
      || (rule.tags != null && (Array.isArray(rule.tags) || typeof rule.tags !== "object"
        || Object.values(rule.tags).some(v => typeof v !== "string" || v.includes("${"))))
      || (rule.aggregation === "individual" && (rule.name != null || Object.keys(rule.tags ?? {}).length > 0))
      || (rule.transaction != null && (!rule.name || rule.scope !== "request"))
      || [rule.transaction, rule.name].some(v => v != null && (typeof v !== "string" || !v.trim() || v.includes("${")))) return null;
  }
  return rules as SourceRule[];
}
