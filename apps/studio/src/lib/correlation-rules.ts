// The correlation rules editor: built-in rules (read only, switched on or off) and the user's or
// project's own rules, kept in a file of the built-in format plus `disabledRules` and
// `enabled: false`. Everything here returns new values; the editor saves the file as a whole.

export type RuleDef = {
  id: string;
  name: string;
  variableName: string;
  extractorType?: "REGEX" | "JSON_PATH";
  responseField?: "BODY" | "HEADERS";
  expression: string;
  template?: string;
  maxMatches?: number;
  enabled?: boolean;
  group?: string;
};
export type RuleGroup = { name: string; rules: RuleDef[] };
export type RuleFile = { format?: string; description?: string; disabledRules?: string[]; groups: RuleGroup[] };
export type RuleRow = { rule: RuleDef; builtin: boolean; enabled: boolean; overridden?: boolean };
export type RuleListGroup = { name: string; rows: RuleRow[] };

export const FORMAT = "breaktest-predefined-correlations-v1";

/** Any accepted rule file (`groups`, `rules` or a plain list; null for none) as groups. */
export function readRuleFile(data: unknown): RuleFile {
  if (!data || typeof data !== "object") return { format: FORMAT, groups: [] };
  const value = data as Record<string, unknown>;
  const disabledRules = Array.isArray(value.disabledRules) ? value.disabledRules.filter((id): id is string => typeof id === "string") : [];
  let groups: RuleGroup[];
  if (Array.isArray(value.groups)) groups = (value.groups as RuleGroup[]).map((g) => ({ name: String(g.name ?? "Custom"), rules: Array.isArray(g.rules) ? [...g.rules] : [] }));
  else {
    const list = (Array.isArray(data) ? data : Array.isArray(value.rules) ? value.rules : []) as RuleDef[];
    const byGroup = new Map<string, RuleDef[]>();
    for (const rule of list) {
      const name = rule.group ?? "Custom";
      byGroup.set(name, [...(byGroup.get(name) ?? []), rule]);
    }
    groups = [...byGroup].map(([name, rules]) => ({ name, rules }));
  }
  return { ...(Array.isArray(data) ? {} : value), format: typeof value.format === "string" ? value.format : FORMAT, disabledRules, groups } as RuleFile;
}

/** What is written: no empty `disabledRules`, no empty groups. */
export function ruleFileData(file: RuleFile): RuleFile {
  const out: RuleFile = { ...file, format: file.format ?? FORMAT, groups: file.groups.filter((g) => g.rules.length) };
  if (!out.disabledRules?.length) delete out.disabledRules;
  return out;
}

/** The list the editor shows: built-in groups first (a rule of the file with the same id
 * replaces the built-in one, as on import), then the file's other groups. */
export function ruleList(builtin: RuleFile, own: RuleFile): RuleListGroup[] {
  const ownIds = new Set(own.groups.flatMap((g) => g.rules.map((r) => r.id)));
  const disabled = new Set(own.disabledRules ?? []);
  const groups: RuleListGroup[] = builtin.groups.map((g) => ({
    name: g.name,
    rows: g.rules.filter((r) => !ownIds.has(r.id)).map((rule) => ({ rule, builtin: true, enabled: !disabled.has(rule.id) })),
  }));
  const builtinIds = new Set(builtin.groups.flatMap((g) => g.rules.map((r) => r.id)));
  for (const g of own.groups) {
    let target = groups.find((x) => x.name === g.name);
    if (!target) groups.push((target = { name: g.name, rows: [] }));
    target.rows.push(...g.rules.map((rule) => ({ rule, builtin: false, enabled: rule.enabled !== false && !disabled.has(rule.id), overridden: builtinIds.has(rule.id) })));
  }
  return groups.filter((g) => g.rows.length);
}

/** Only the rows matching a search in name, id, variable or expression. */
export function filterList(groups: RuleListGroup[], search: string): RuleListGroup[] {
  const q = search.trim().toLowerCase();
  if (!q) return groups;
  return groups
    .map((g) => ({ name: g.name, rows: g.name.toLowerCase().includes(q) ? g.rows : g.rows.filter(({ rule }) => [rule.id, rule.name, rule.variableName, rule.expression].some((t) => t?.toLowerCase().includes(q))) }))
    .filter((g) => g.rows.length);
}

/** Switches rules on or off: built-in ones through `disabledRules`, own ones with `enabled`. */
export function setEnabled(own: RuleFile, rows: RuleRow[], on: boolean): RuleFile {
  const disabled = new Set(own.disabledRules ?? []);
  const ownIds = new Set<string>();
  for (const row of rows) {
    if (row.builtin) on ? disabled.delete(row.rule.id) : disabled.add(row.rule.id);
    else {
      ownIds.add(row.rule.id);
      disabled.delete(row.rule.id);
    }
  }
  const groups = own.groups.map((g) => ({
    ...g,
    rules: g.rules.map((r) => {
      if (!ownIds.has(r.id)) return r;
      const next = { ...r };
      if (on) delete next.enabled;
      else next.enabled = false;
      return next;
    }),
  }));
  return { ...own, disabledRules: [...disabled], groups };
}

/** Adds a rule to a group, or replaces the one that had `previousId` (moving it when the group
 * changed). */
export function putRule(own: RuleFile, group: string, rule: RuleDef, previousId?: string): RuleFile {
  const clean: RuleDef = { ...rule };
  delete clean.group;
  const groups = own.groups.map((g) => ({ ...g, rules: [...g.rules] }));
  const where = previousId === undefined ? -1 : groups.findIndex((g) => g.rules.some((r) => r.id === previousId));
  if (where >= 0 && groups[where].name === group) {
    const at = groups[where].rules.findIndex((r) => r.id === previousId);
    groups[where].rules[at] = clean;
  } else {
    if (where >= 0) groups[where].rules = groups[where].rules.filter((r) => r.id !== previousId);
    let target = groups.find((g) => g.name === group);
    if (!target) groups.push((target = { name: group, rules: [] }));
    target.rules.push(clean);
  }
  return { ...own, groups: groups.filter((g) => g.rules.length) };
}

export function deleteRule(own: RuleFile, id: string): RuleFile {
  return { ...own, disabledRules: (own.disabledRules ?? []).filter((d) => d !== id), groups: own.groups.map((g) => ({ ...g, rules: g.rules.filter((r) => r.id !== id) })).filter((g) => g.rules.length) };
}

/** An id from a name: lowercase words joined by `-`, made unique. */
export function ruleId(name: string, taken: Set<string>): string {
  const base = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "rule";
  let id = base;
  for (let n = 2; taken.has(id); n++) id = `${base}-${n}`;
  return id;
}

/** A variable name from a name: lowercase words joined by `_`. */
export function variableName(name: string): string {
  const v = name.toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "");
  return /^[0-9]/.test(v) ? `v_${v}` : v || "value";
}

/** What is wrong with a rule before it is saved; `taken` holds the other rules' ids. */
export function ruleProblems(rule: RuleDef, group: string, taken: Set<string>): string[] {
  const problems: string[] = [];
  if (!/^[A-Za-z0-9][A-Za-z0-9_.-]*$/.test(rule.id)) problems.push("The id needs letters or digits (and - _ .).");
  else if (taken.has(rule.id)) problems.push(`Another rule already has the id \`${rule.id}\`.`);
  if (!group.trim()) problems.push("Choose a group.");
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(rule.variableName)) problems.push("The variable name takes letters, digits and _, and does not start with a digit.");
  if (!rule.expression.trim()) problems.push("The expression is empty.");
  else if ((rule.extractorType ?? "REGEX") === "JSON_PATH" && !rule.expression.trim().startsWith("$")) problems.push("A JSON path starts with $.");
  if (rule.maxMatches !== undefined && !(Number.isInteger(rule.maxMatches) && rule.maxMatches >= 1)) problems.push("Maximum matches is a whole number of at least 1.");
  return problems;
}

/** A new rule to fill in. */
export function blankRule(taken: Set<string>): RuleDef {
  return { id: ruleId("new rule", taken), name: "New rule", variableName: "new_rule", extractorType: "REGEX", responseField: "BODY", expression: "", template: "$1$" };
}
