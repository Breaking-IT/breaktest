import schema from '../../../../schemas/plan.schema.json' with {type: 'json'};
import { addIn, deleteIn, getIn, isObject, renameIn, setIn, type Json } from "./form-value.ts";
export type FormSchema = { [key: string]: any };
export type FormPath = (string | number)[];
export function resolveSchema(s: FormSchema): FormSchema {
  if (!s.$ref) return s;
  const ref = s.$ref.split('/').slice(1).reduce((v: any, k: string) => v?.[k], schema) ?? {};
  const {$ref, ...rest} = s;
  return {...resolveSchema(ref), ...rest};
}
export function schemaVariants(s: FormSchema): FormSchema[] {
  const resolved = resolveSchema(s);
  const choices = resolved.oneOf ?? resolved.anyOf;
  if (!choices) return [resolved];
  const {oneOf, anyOf, ...base} = resolved;
  return choices.flatMap((v: FormSchema) => schemaVariants(v).map(c => ({...base, ...c, ...(base.properties || c.properties ? {properties: {...base.properties, ...c.properties}} : {})}))).filter((v: FormSchema) => v.type !== 'null');
}
/** The schema of each TypeScript step the form inspector shows, by kind. A step's form model is
 * `{ [kind]: value }`: the options of a request, the pause of a think, a transaction's name or
 * a parallel's limit. */
const stepSchemas: Record<string, FormSchema> = {
  request: {$ref: '#/$defs/Request'},
  think: {$ref: '#/$defs/Think'},
  transaction: {type: 'object', properties: {name: {description: 'Transaction name shown in the results.', type: 'string'}}, required: ['name']},
  parallel: {type: 'object', properties: {maxConcurrency: {description: 'The most branches in flight at once.', type: 'integer', minimum: 1}}},
};
/** The schema of the value at a path: in a plan, or in a step's form model (stepSchemas). */
export function schemaAt(path: FormPath): FormSchema {
  const step = path.length && Object.hasOwn(stepSchemas, String(path[0])) ? stepSchemas[String(path[0])] : undefined;
  let candidates: FormSchema[] = [step ?? schema];
  for (const key of step ? path.slice(1) : path) candidates = candidates.flatMap(schemaVariants).flatMap(s => s.properties?.[key] ? [s.properties[key]] : /^\d+$/.test(String(key)) && s.items ? [s.items] : s.additionalProperties && typeof s.additionalProperties === 'object' ? [s.additionalProperties] : []);
  return candidates.length === 1 ? candidates[0] : {anyOf: candidates};
}
export function variantIndex(s: FormSchema, value: unknown, variants: FormSchema[] = schemaVariants(s)): number {
  const matches = (v: FormSchema) => {
    const types = [v.type].flat();
    if (value === undefined || value === null) return false;
    if (v.const !== undefined) return value === v.const;
    if (v.enum) return v.enum.includes(value);
    if (Array.isArray(value)) return types.includes('array');
    if (typeof value === 'object') return (types.includes('object') || v.properties) && (v.required ?? []).every((k: string) => k in value);
    return types.includes(typeof value === 'number' && Number.isInteger(value) ? 'integer' : typeof value) || (typeof value === 'number' && types.includes('number'));
  };
  const index = variants.findIndex(matches);
  return index < 0 ? 0 : index;
}
export function fieldLabel(key: string): string {
  const labels: Record<string,string> = {in:'Input', not:'Negated checks', equals:'Equals', status:'HTTP status', contains:'Contains text', notContains:'Does not contain', regex:'Regular expression', jsonpath:'JSONPath', css:'CSS selector', xpath:'XPath', header:'Header', boundary:'Left / right boundaries', namespaces:'XML namespaces', fragment:'Return XML fragment', required:'Fail if no match', default:'Fallback value', compat:'Additional variable names', from:'Source', which:'Which match', as:'Variable', of:'Percent', for:'Duration', by:'Choose by', maxConnectionsPerHost:'Connections per host', response:'Retain response', report:'Record results', perUser:'Independent per user'};
  return labels[key] ?? key.replace(/([a-z0-9])([A-Z])/g, (_, a, b) => `${a} ${b.toLowerCase()}`).replace(/\b(url|http|csv|tls|dns|json|xml)\b/g, w => w.toUpperCase()).replace(/^./, c => c.toUpperCase());
}
export function propertyLabel(key: string, child: FormSchema): string {
  if (key === "version" && [child, ...(child.anyOf ?? [])].some(s => s.$ref === "#/$defs/HttpVersion")) return "HTTP version";
  return fieldLabel(key);
}
export function variantLabel(s: FormSchema): string {
  if(s.const !== undefined)return String(s.const);
  return (s.required?.length ? s.required.map(fieldLabel).join(' + ') : s.enum?.join(' / ') ?? [s.type].flat().filter(t=>t !== 'null').join(' / ')) || 'Value';
}
/** Defaults the engine applies that the schema only describes in prose. */
const documentedDefaults: Record<string, unknown> = {
  // A profile's (or a flow override's) HTTP settings.
  'http.connectTimeout': '10s', 'http.responseTimeout': '60s', 'http.version': 'auto', 'http.followRedirects': false,
  'http.keepAlive': true, 'http.maxConnectionsPerHost': 6,
  'request.preflight': false, 'request.preflightSuffix': '_preflight',
  'request.response': 'Analysis and validation only', 'request.report': 'always',
};
/** What applies when the field is not written: shown grey in the form, and never written to the file. */
export function formDefault(path: FormPath, s: FormSchema): unknown {
  if (s.default !== undefined && s.default !== null) return s.default;
  const field = path.at(-1);
  if (path.at(-2) === 'request' && ['timeout','connectTimeout','version','keepAlive','followRedirects'].includes(String(field))) {
    return documentedDefaults['http.' + (field === 'timeout' ? 'responseTimeout' : field)];
  }
  return documentedDefaults[path.slice(-2).join('.')];
}
export function initialValue(s: FormSchema, depth = 0): unknown {
  s = schemaVariants(s)[0] ?? {};
  if (s.default !== undefined && s.default !== null) return structuredClone(s.default);
  if (s.const !== undefined) return s.const;
  if (s.enum?.length) return s.enum[0];
  const types = [s.type].flat();
  if (types.includes('array')) return [];
  if (types.includes('object') || s.properties) return depth > 8 ? {} : Object.fromEntries((s.required ?? []).map((k: string) => [k, initialValue(s.properties?.[k] ?? {}, depth + 1)]));
  if (types.includes('string')) return '';
  if (types.includes('boolean')) return false;
  if (types.includes('number') || types.includes('integer')) return s.minimum ?? 0;
  return '';
}
/** Field values follow the schema: strings like "001" and "false" stay strings. */
export function fieldValue(raw: string, s: FormSchema): unknown {
  const variants = schemaVariants(s), types = variants.flatMap(v => [v.type].flat());
  if (types.includes('string')) return raw;
  if (types.includes('boolean')) {
    if (!['true','false'].includes(raw)) throw new Error('Choose true or false.');
    return raw === 'true';
  }
  if (types.includes('number') || types.includes('integer')) {
    const number = Number(raw);
    if (!raw.trim() || !Number.isFinite(number) || (types.includes('integer') && !types.includes('number') && !Number.isInteger(number))) throw new Error('Enter a valid number.');
    const active = variants[0];
    if (active.minimum !== undefined && number < active.minimum) throw new Error(`Must be at least ${active.minimum}.`);
    return number;
  }
  return raw;
}
/** The form model with the value at `path` set, or taken out with `remove`. */
export function editFormValue(data: unknown, path: FormPath, value: unknown, remove = false): Json {
  let next = data as Json;
  // An extractor's old spellings go when the new one is set.
  if (path.includes('extract') && path.at(-1) === 'which') next = deleteIn(next, [...path.slice(0,-1), 'match']);
  if (path.includes('extract') && path.at(-1) === 'from') next = deleteIn(next, [...path.slice(0,-1), 'source']);
  return remove ? deleteIn(next, path) : setIn(next, path, value);
}
/** The form model with `value` added to the list at `path`, made when missing. */
export function addFormItem(data: unknown, path: FormPath, value: unknown): Json {
  return addIn(data, path, value);
}
/** The form model with the key `from` of the mapping at `path` named `to`, in its place. */
export function renameFormKey(data: unknown, path: FormPath, from: string, to: string): Json {
  const map = getIn(data, path);
  if (!isObject(map) || !to.trim()) throw new Error('Enter a nonempty name.');
  if (from !== to && Object.prototype.hasOwnProperty.call(map, to)) throw new Error('That name already exists.');
  return renameIn(data, path, from, to);
}

export function arrayItemSeed(path: FormPath, item: FormSchema): unknown {
  if (path.at(-1) === 'assert') return {status:200};
  return initialValue(item);
}
