import schema from '../../../../schemas/plan.schema.json' with {type: 'json'};
import {parseDocument, isMap, isSeq, isScalar} from 'yaml';
import { writeYaml } from "./yaml-write.ts";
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
/** The schema of the value at a path. A project keeps each flow and shared transaction in a
 * file of its own, whose paths start at the flow (`steps`, `overrides`) instead of at the plan. */
export function schemaAt(path: FormPath): FormSchema {
  const inPlan = !path.length || String(path[0]) in schema.properties;
  let candidates: FormSchema[] = [inPlan ? schema : schema.properties.flows.additionalProperties];
  for (const key of path) candidates = candidates.flatMap(schemaVariants).flatMap(s => s.properties?.[key] ? [s.properties[key]] : /^\d+$/.test(String(key)) && s.items ? [s.items] : s.additionalProperties && typeof s.additionalProperties === 'object' ? [s.additionalProperties] : []);
  return candidates.length === 1 ? candidates[0] : {anyOf: candidates};
}
/** The variants a form offers. A bare string is only the shorthand spelling of a throttle, so
 * it is not offered as a type to choose, though an existing string value still shows. */
export function formVariants(s: FormSchema, path: FormPath, value: unknown): FormSchema[] {
  const variants = schemaVariants(s);
  if (path.at(-1) !== 'throttle' || typeof value === 'string') return variants;
  const objects = variants.filter(v => v.type !== 'string' || v.enum || v.const !== undefined);
  return objects.length ? objects : variants;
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
  const labels: Record<string,string> = {in:'Input', not:'Negated checks', equals:'Equals', status:'HTTP status', contains:'Contains text', notContains:'Does not contain', regex:'Regular expression', jsonpath:'JSONPath', css:'CSS selector', xpath:'XPath', header:'Header', boundary:'Left / right boundaries', namespaces:'XML namespaces', fragment:'Return XML fragment', required:'Fail if no match', default:'Fallback value', compat:'Additional variable names', from:'Source', which:'Which match', as:'Variable', of:'Percent', for:'Duration', by:'Choose by', maxConnectionsPerHost:'Connections per host', response:'Retain response', report:'Record results', cacheExpires:'Honor cache freshness', perUser:'Independent per user'};
  return labels[key] ?? key.replace(/([a-z0-9])([A-Z])/g, (_, a, b) => `${a} ${b.toLowerCase()}`).replace(/\b(url|http|csv|tls|dns|json|xml)\b/g, w => w.toUpperCase()).replace(/^./, c => c.toUpperCase());
}
export function variantLabel(s: FormSchema): string {
  if(s.const !== undefined)return String(s.const);
  return (s.required?.length ? s.required.map(fieldLabel).join(' + ') : s.enum?.join(' / ') ?? [s.type].flat().filter(t=>t !== 'null').join(' / ')) || 'Value';
}
/** Defaults the engine applies that the schema only describes in prose. */
const documentedDefaults: Record<string, unknown> = {
  'parallel.maxConcurrency': 100, 'while.maxIterations': 1000,
  // A profile's (or a flow override's) HTTP settings.
  'http.connectTimeout': '10s', 'http.responseTimeout': '60s', 'http.version': 'auto', 'http.followRedirects': false,
  'http.keepAlive': true, 'http.maxConnectionsPerHost': 6, 'http.cache': false, 'http.cacheExpires': true,
  'scripts.timeout': '5s',
};
/** What applies when the field is not written: shown grey in the form, and never written to YAML. */
export function formDefault(path: FormPath, s: FormSchema): unknown {
  if (s.default !== undefined && s.default !== null) return s.default;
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
export function editFormValue(text: string, path: FormPath, value: unknown, remove = false): string {
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error('Fix YAML syntax before editing fields.');
  if (path.includes('extract') && path.at(-1) === 'which') doc.deleteIn([...path.slice(0,-1), 'match']);
  if (path.includes('extract') && path.at(-1) === 'from') doc.deleteIn([...path.slice(0,-1), 'source']);
  // Replacing a scalar's value retains its inline comment and quoting style.
  const existing = doc.getIn(path, true);
  if (remove) doc.deleteIn(path);
  else if (isScalar(existing) && (value === null || typeof value !== 'object')) existing.value = value;
  else doc.setIn(path, doc.createNode(value));
  return writeYaml(doc);
}
export function addFormItem(text: string, path: FormPath, value: unknown): string {
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error('Fix YAML syntax before editing fields.');
  const list = doc.getIn(path, true);
  if (isSeq(list)) list.add(doc.createNode(value));
  else doc.setIn(path, doc.createNode([value]));
  return writeYaml(doc);
}
export function renameFormKey(text: string, path: FormPath, from: string, to: string): string {
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error('Fix YAML syntax before editing fields.');
  const map = doc.getIn(path, true);
  if (!isMap(map) || !to.trim()) throw new Error('Enter a nonempty name.');
  if (from !== to && map.has(to)) throw new Error('That name already exists.');
  const pair = map.items.find(p => String(p.key) === from);
  if (pair && isScalar(pair.key)) pair.key.value = to;
  return writeYaml(doc);
}

export function arrayItemSeed(path: FormPath, item: FormSchema): unknown {
  if (resolveSchema(item).oneOf?.some((s: FormSchema) => s.properties?.request)) return {request:{path:'/'}};
  if (path.at(-1) === 'assert') return {status:200};
  return initialValue(item);
}
