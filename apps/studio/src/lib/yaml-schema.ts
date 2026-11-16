// The plan's JSON schemas as the editor sees them: which schema a file follows, what is allowed
// at a path, and a sample skeleton for each value. Everything here is derived from the schema
// files, so a change to the format shows up in completion without touching this module; only
// the few samples in SAMPLES are written by hand, keyed by definition name, and anything not
// listed there falls back to a generated skeleton.
import plan from '../../../../schemas/plan.schema.json' with {type:'json'};
import flow from '../../../../schemas/flow.schema.json' with {type:'json'};
import fragment from '../../../../schemas/fragment.schema.json' with {type:'json'};
import headers from '../../../../schemas/headers.schema.json' with {type:'json'};

export type Schema = Record<string, any>;
/** `fragment` is a shared transaction file, `headers` a shared header set file. */
export type FileKind = 'plan' | 'flow' | 'fragment' | 'headers';
export const schemas: Record<FileKind, Schema> = {plan, flow, fragment, headers};

/** The schema a file's `$schema=` modeline names, as the engine reads it (load.rs `modeline`):
 * the file name of the first `$schema=` value in the first 600 characters, before any `#` or
 * `?`, is `<kind>.schema.json`. */
export function schemaModeline(text: string): FileKind | null {
  const head = text.slice(0, 600);
  const at = head.indexOf('$schema=');
  if (at < 0) return null;
  const value = (head.slice(at + '$schema='.length).trimStart().match(/^\S*/)?.[0] ?? '').split(/[#?]/)[0];
  const name = value.split(/[/\\]/).pop() ?? '';
  const kind = name.endsWith('.schema.json') ? name.slice(0, -'.schema.json'.length) : '';
  return (['plan', 'flow', 'fragment', 'headers'] as const).find((k) => k === kind) ?? null;
}

/** Which schema a file follows: its `$schema=` modeline, else its folder in a project
 * (`flows/`, `shared/transactions/`, `shared/headers/`). */
export function fileKind(file: string | undefined, text = ''): FileKind {
  const modeline = schemaModeline(text);
  if (modeline) return modeline;
  if (file && /(^|\/)flows\/[^/]+\.ya?ml$/i.test(file)) return 'flow';
  if (file && /(^|\/)shared\/transactions\/[^/]+\.ya?ml$/i.test(file)) return 'fragment';
  if (file && /(^|\/)shared\/headers\/[^/]+\.ya?ml$/i.test(file)) return 'headers';
  return 'plan';
}
export function schemaFor(file: string | undefined, text = ''): Schema { return schemas[fileKind(file, text)]; }

const defsOf = (root: Schema): Record<string, Schema> => root.$defs ?? root.definitions ?? {};
const refName = (s: Schema): string | undefined => typeof s?.$ref === 'string' ? s.$ref.split('/').pop() : undefined;
export function resolve(root: Schema, s: Schema): Schema {
  for (let guard = 0; s?.$ref && guard < 20; guard++) s = defsOf(root)[refName(s)!] ?? {};
  return s ?? {};
}
/** A schema with all its `anyOf` / `oneOf` alternatives, references resolved. */
export function variants(root: Schema, s: Schema): Schema[] {
  if (!s || typeof s !== 'object') return [];
  if (s.$ref) return variants(root, resolve(root, s));
  return [s, ...(s.anyOf ?? s.oneOf ?? []).flatMap((v: Schema) => variants(root, v))];
}
/** Every schema that may apply at `path` (keys and list indexes from the document root). */
export function schemasAt(root: Schema, path: (string | number)[]): Schema[] {
  let values: Schema[] = [root];
  for (const raw of path) {
    const key = String(raw);
    values = values.flatMap((v) => variants(root, v)).flatMap((s) =>
      s.properties?.[key] ? [s.properties[key]]
      : /^\d+$/.test(key) && s.items ? [s.items]
      : s.additionalProperties && typeof s.additionalProperties === 'object' ? [s.additionalProperties] : []);
  }
  return values.flatMap((v) => variants(root, v));
}
const isNull = (s: Schema) => s?.type === 'null';
const typesOf = (s: Schema): string[] => [s.type ?? (s.properties || s.additionalProperties ? 'object' : s.items ? 'array' : [])].flat().filter((t: string) => t !== 'null');
export const isObject = (s: Schema) => typesOf(s).includes('object') || !!s.properties;
export const isArray = (s: Schema) => typesOf(s).includes('array');

/** The first description along a schema and its alternatives. */
export function describe(root: Schema, s: Schema): string {
  return s?.description ?? variants(root, s).find((v) => v.description)?.description ?? '';
}
/** A one-word idea of a value's type, for the completion list. */
export function typeLabel(root: Schema, s: Schema): string {
  const all = variants(root, s).filter((v) => !isNull(v));
  const enums = all.flatMap((v) => v.enum ?? (v.const !== undefined ? [v.const] : []));
  if (enums.length) return enums.slice(0, 4).join(' | ') + (enums.length > 4 ? ' | …' : '');
  const types = new Set(all.flatMap((v) => typesOf(v)).map((t) => t === 'array' ? 'list' : t === 'object' ? 'map' : t === 'integer' ? 'number' : t));
  return [...types].join(' | ');
}

// Snippet templates: `${text}` is a field the cursor visits (CodeMirror syntax); literal braces
// are escaped so a BreakTest `${var}` in a sample never turns into a field.
export const field = (text = '') => '${' + escapeBraces(text) + '}';
const escapeBraces = (text: string) => text.replace(/[{}]/g, (m) => '\\' + m);
/** A snippet template as the text it inserts. */
export function plainOf(template: string): string {
  return template.replace(/\$\{((?:\\[{}]|[^{}])*)\}/g, (_, v) => v).replace(/\\([{}])/g, '$1');
}

/** A value's skeleton: inline text, or lines (relative to the key's own indentation). */
export type Sample = {inline: string} | {block: string[]};
/** Hand-written list items, keyed by `$defs` name and the key they start with: picking that
 * key for a new item inserts the whole item (a closed or an open stage, a test's flow entry).
 * Lines are relative to the item's first key; `unit` is one level of indentation. */
const ITEMS: Record<string, Record<string, (unit: string) => string[]>> = {
  Workload: {flow: (u) => [`flow: ${field()}`, 'stages:', `${u}- users: ${field('1')}`, `${u}  ramp: ${field('1m')}`]},
  Stage: {
    users: () => [`users: ${field('10')}`, `ramp: ${field('1m')}`],
    rate: () => [`rate: ${field('1')}`, `rampTo: ${field('5')}`, `ramp: ${field('1m')}`],
  },
};
/** The whole item a list of `items` gets for `key`, from ITEMS. */
export function itemSample(items: Schema | undefined, key: string, unit: string): string[] | undefined {
  const name = items ? refName(items) : undefined;
  return name ? ITEMS[name]?.[key]?.(unit) : undefined;
}
/** Hand-written samples where the generated one would be thin, keyed by `$defs` name. */
const SAMPLES: Record<string, (unit: string) => Sample> = {
  Request: () => ({block: [`name: ${field()}`, `method: ${field('GET')}`, `path: ${field('/')}`]}),
  Extract: () => ({block: [`jsonpath: ${field('$.id')}`]}),
  LoadTest: (u) => ({block: [`duration: ${field('10m')}`, 'flows:', ...ITEMS.Workload.flow(u).map((line, i) => u + (i ? '  ' : '- ') + line)]}),
  Workload: (u) => ({block: ITEMS.Workload.flow(u)}),
  Stage: (u) => ({block: ITEMS.Stage.users(u)}),
  Profile: (u) => ({block: ['http:', `${u}baseUrl: ${field('http://localhost')}`]}),
  ScriptRef: () => ({block: [`file: ${field('scripts/script.js')}`]}),
  Csv: () => ({block: [`file: ${field('data/users.csv')}`]}),
  Duration: () => ({inline: field('1s')}),
  Think: () => ({inline: field('1s')}),
};
/** What a new entry of a mapping of named things is called in the completion list. */
const ENTRY_LABELS: Record<string, string> = {LoadTest: 'test', Profile: 'profile', Flow: 'flow', Fragment: 'transaction'};
/** A new named entry for a mapping whose values follow `values` (`tests:` gets a test). */
export function entrySample(root: Schema, values: Schema | undefined, unit: string): {label: string; description: string; sample: Sample} | undefined {
  const name = values ? refName(values) : undefined;
  if (!name || !ENTRY_LABELS[name]) return undefined;
  return {label: ENTRY_LABELS[name], description: describe(root, values!), sample: sample(root, values!, unit)};
}
/** A sample from the description, as in "a class such as `2xx`". */
function exampleOf(s: Schema): string {
  // Only value-looking examples (`200`, `2xx`, `6/min`); a plain word is usually another key.
  for (const m of String(s.description ?? '').matchAll(/`([^`\s{}$#:.]{1,30})`/g)) if (/[^A-Za-z_]/.test(m[1])) return m[1];
  if (typeof s.pattern === 'string' && s.pattern.includes('ms|s')) return '1s';
  return '';
}
export function sample(root: Schema, schema: Schema, unit: string, depth = 0): Sample {
  let s = schema ?? {};
  for (let guard = 0; s.$ref && guard < 20; guard++) {
    const name = refName(s)!;
    if (SAMPLES[name]) return SAMPLES[name](unit);
    s = defsOf(root)[name] ?? {};
  }
  if (depth > 3) return {inline: field()};
  const alternatives: Schema[] | undefined = s.anyOf ?? s.oneOf;
  if (alternatives) {
    const usable = alternatives.filter((a) => !isNull(a));
    // Plain values with an example in the description ("a code such as `200`") use it.
    const scalar = (a: Schema) => { const r = resolve(root, a); return typesOf(r).length > 0 && !isObject(r) && !isArray(r) && !r.enum && r.const === undefined; };
    if (!s.properties && usable.every(scalar)) {
      // Text, number or true/false: an example if the description has one, else left blank.
      if (exampleOf(s) || new Set(usable.map((a) => typesOf(resolve(root, a))[0])).size > 1) return {inline: field(exampleOf(s))};
    }
    // A choice of single-key mappings (a step, a delay shape) is written as its first choice.
    const pick = s.properties ? usable.find((a) => isObject(resolve(root, a))) : usable[0];
    if (pick) return sample(root, pick, unit, depth);
  }
  if (s.const !== undefined) return {inline: field(String(s.const))};
  if (s.enum?.length) return {inline: field(String(s.enum[0]))};
  if (s.default !== undefined && typeof s.default !== 'object') return {inline: field(String(s.default))};
  const type = typesOf(s)[0];
  if (type === 'boolean') return {inline: field('true')};
  if (type === 'integer' || type === 'number') return {inline: field(String(s.minimum > 0 ? s.minimum : 1))};
  if (type === 'string' || !type) return {inline: field(exampleOf(s))};
  if (type === 'array') {
    const item = s.items ?? {};
    if (!variants(root, item).some(isObject)) return {inline: `[${field()}]`};
    if (depth >= 1) return {block: [`- ${field()}`]};
    const inner = sample(root, item, unit, depth + 1);
    return 'inline' in inner ? {block: [`- ${inner.inline}`]} : {block: inner.block.map((line, i) => (i ? '  ' : '- ') + line)};
  }
  const props: Record<string, Schema> = s.properties ?? {};
  let keys: string[] = s.required ?? [];
  if (!keys.length) keys = Object.keys(props).slice(0, 1);
  if (!keys.length) {
    if (s.additionalProperties && typeof s.additionalProperties === 'object') return {block: entry(field('name'), sample(root, s.additionalProperties, unit, depth + 1), unit)};
    return {inline: '{}'};
  }
  return {block: keys.flatMap((key) => entry(key, sample(root, props[key] ?? {}, unit, depth + 1), unit))};
}
/** `key: value`, or the key with its block below it. */
export function entry(key: string, value: Sample, unit: string): string[] {
  return 'inline' in value ? [`${key}: ${value.inline}`] : [`${key}:`, ...value.block.map((line) => unit + line)];
}

/** One key a mapping at some path may hold, with what the schema says about it. */
export type KeyOption = {key: string; schema: Schema; description: string; type: string; step: boolean};
/** The keys a mapping matching `schemas` may hold. Single-key alternatives (a step's kind) come
 * first, marked `step`. */
export function keyOptions(root: Schema, all: Schema[]): KeyOption[] {
  const found = new Map<string, KeyOption>();
  const add = (key: string, schema: Schema, step: boolean, fallback = '') => {
    if (found.has(key)) return;
    found.set(key, {key, schema, step, description: (schema.description ?? (fallback || describe(root, schema))).trim(), type: typeLabel(root, schema)});
  };
  for (const s of all) for (const alt of (s.oneOf ?? s.anyOf ?? []) as Schema[]) {
    const v = resolve(root, alt), keys = Object.keys(v.properties ?? {});
    if (keys.length === 1 && v.required?.includes(keys[0])) add(keys[0], v.properties[keys[0]], true, v.description);
  }
  for (const s of all) for (const [key, value] of Object.entries(s.properties ?? {}) as [string, Schema][]) add(key, value, false);
  return [...found.values()];
}
