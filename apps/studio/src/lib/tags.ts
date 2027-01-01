/** Metric tags as the forms edit them: the limits of docs/metric-tags.md, and edits that keep the
 *  order the tags are written in. */
export type Tags = Record<string, string>;
/** A tag that already applies: from the project, the flow or an enclosing transaction. */
export type InheritedTag = { key: string; value: string; source: string };

const MAX_TAGS = 64, MAX_KEY = 64, MAX_VALUE_BYTES = 1024;
const RESERVED = ["time", "sampler", "transaction", "location", "success", "status", "source", "run_id"];

/** Why a key can't be used, for the user; "" when it can. */
export function tagKeyProblem(key: string): string {
  if (!key) return "Enter a tag name.";
  if (RESERVED.includes(key)) return `“${key}” is a built-in name. Choose another tag name.`;
  if (key.length > MAX_KEY) return `Use at most ${MAX_KEY} characters for a tag name.`;
  if (!/^[A-Za-z_][A-Za-z0-9_.-]*$/.test(key)) return "Start a tag name with a letter or underscore. Then use letters, digits, “_”, “.” and “-” only.";
  return "";
}

/** `fixed`: the tags of a flow are read before any user starts, so there is no `vu` yet. */
function valueProblem(value: string, fixed: boolean): string {
  if (fixed && /(^|[^$])(\$\$)*\$\{([^}]*[^.\w$}])?vu\b/.test(value)) return "Flow tags are set before users start, so they can’t use “vu”. Set this tag on a transaction or request instead.";
  if (new TextEncoder().encode(value).length > MAX_VALUE_BYTES) return `Use at most ${MAX_VALUE_BYTES} bytes for a tag value.`;
  return "";
}

/** A tag written somewhere in the project; without a value when that is code a form can't reuse. */
export type UsedTag = { key: string; value?: string };
const byUse = (items: string[]) => {
  const uses = new Map<string, number>();
  for (const item of items) uses.set(item, (uses.get(item) ?? 0) + 1);
  return [...uses].sort(([a, m], [b, n]) => n - m || a.localeCompare(b)).map(([item]) => item);
};
/** The tag names used in the project that are not set here yet, the most used first. */
export function suggestedKeys(used: readonly UsedTag[], here: Tags): string[] {
  return byUse(used.map((tag) => tag.key).filter((key) => !Object.hasOwn(here, key) && !tagKeyProblem(key)));
}
/** The values used with a tag name, the most used first. */
export function suggestedValues(used: readonly UsedTag[], key: string, fixed = false): string[] {
  return byUse(used.flatMap((tag) => tag.key === key && tag.value && !valueProblem(tag.value, fixed) ? [tag.value] : []));
}

/** Sets a tag, or renames `from` to `key` in its place. Throws with a message for the user. */
export function setTag(tags: Tags, key: string, value: string, { from, fixed = false }: { from?: string; fixed?: boolean } = {}): Tags {
  const renamed = key !== from;
  const problem = (renamed ? tagKeyProblem(key) : "") || valueProblem(value, fixed);
  if (problem) throw new Error(problem);
  if (renamed && Object.hasOwn(tags, key)) throw new Error(`The tag “${key}” is already set here.`);
  if (from !== undefined) return Object.fromEntries(Object.entries(tags).map(([k, v]) => k === from ? [key, value] : [k, v]));
  if (Object.keys(tags).length >= MAX_TAGS) throw new Error(`Set at most ${MAX_TAGS} tags.`);
  return { ...tags, [key]: value };
}

/** Without the tag; undefined when none is left, so that `tags` goes from the script. */
export function removeTag(tags: Tags, key: string): Tags | undefined {
  const rest = Object.entries(tags).filter(([k]) => k !== key);
  return rest.length ? Object.fromEntries(rest) : undefined;
}
