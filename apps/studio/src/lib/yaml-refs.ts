// Where things a plan refers to are defined: header sets, shared transactions, flows, profiles,
// variables and files, across the files of a project (plan format version 3, see
// docs/PLAN-FORMAT-V3.md). Every place a definition can live is listed once, in LOCATIONS /
// REFERENCE_KEYS below (and, for a project's one-item-per-file folders, in `fileKind` of
// yaml-schema.ts); adjust those when the format changes and hover, go-to-definition and
// completion follow.
import {isMap, isScalar, isSeq, parseDocument, type Node as YamlNode} from 'yaml';
import {parsed} from './yaml-cache.ts';
import {fileKind} from './yaml-schema.ts';
import {includeCovers, includeEntries, isPatternOrFolder} from './project-include.ts';

/** Named things, as paths from a file's root (`*` is any key). */
export const LOCATIONS = {
  headerSet: [['shared', 'headers']],
  sharedBlock: [['shared', 'transactions']],
  flow: [['flows']],
  profile: [['profiles']],
  /** Variables of a profile: a value known before the run. */
  variables: [['profiles', '*', 'variables']],
  /** Variables a flow sets over the profile's, in the plan (`*` is the flow id) or at the top of
   * a flow file (the file name is the flow id). */
  overrideVariables: [['flows', '*', 'overrides', 'variables'], ['overrides', 'variables']],
  /** Value files (.yaml/.json/.xml: values; .csv or `{file: ...}`: columns) of a profile. */
  valueFiles: [['profiles', '*', 'files']],
} as const;
/** Keys whose value (or list items) names something defined elsewhere. */
export const REFERENCE_KEYS: Record<string, RefKind> = {
  useHeaders: 'headerSet', call: 'sharedBlock', include: 'file', flow: 'flow', profile: 'profile', file: 'file',
};
/** Keys whose list of plain names refers to flows (a test's setup and teardown). */
const FLOW_LIST_KEYS = new Set(['setup', 'teardown']);
/** Mappings whose keys are free names (a header or variable named `flow` is not a reference). */
const FREE_MAPS = new Set(['headers', 'variables', 'query', 'set', 'hosts', 'form', 'json', 'extract']);

export type RefKind = 'headerSet' | 'sharedBlock' | 'flow' | 'profile' | 'file' | 'variable' | 'function' | 'expression';
export type Reference = {kind: RefKind; name: string; from: number; to: number};
export type VarSource = 'profile' | 'profileFile' | 'override' | 'set' | 'extract' | 'csv' | 'script' | 'loop' | 'counter' | 'random';
export type Definition = {
  kind: RefKind; name: string; file: string; from: number; to: number; line: number;
  source?: VarSource; detail?: string; value?: string; profile?: string; flow?: string; headers?: [string, string][];
};
export type ProjectIndex = {
  files: Record<string, string>; definitions: Definition[];
  /** CSV steps whose columns could not be read (no `variables`, file not available). */
  unreadCsv: Definition[];
};

/** Turns `./data/x.csv` into `data/x.csv`. */
export const normalizePath = (path: string) => path.replace(/\\/g, '/').replace(/^(\.\/)+/, '');

type Path = (string | number)[];
type Hit = {node: YamlNode; path: Path; key: boolean};
function scalarAt(node: unknown, pos: number, path: Path = []): Hit | null {
  if (isMap(node)) {
    for (const pair of node.items) {
      const key = isScalar(pair.key) ? String(pair.key.value) : '';
      if (isScalar(pair.key) && pair.key.range && pos >= pair.key.range[0] && pos <= pair.key.range[1]) return {node: pair.key, path: [...path, key], key: true};
      const inner = scalarAt(pair.value, pos, [...path, key]);
      if (inner) return inner;
    }
  } else if (isSeq(node)) {
    for (let i = 0; i < node.items.length; i++) { const inner = scalarAt(node.items[i], pos, [...path, i]); if (inner) return inner; }
  } else if (isScalar(node) && node.range && pos >= node.range[0] && pos <= node.range[1]) return {node, path, key: false};
  return null;
}
/** The scalar under `pos` and its path, or null; `key` when it is a mapping key. */
export function nodeAt(text: string, pos: number): Hit | null {
  try { return scalarAt(parsed(text).contents, pos); } catch { return null; }
}

/** The `${...}` template around `pos` on its line, innermost first; `$$` escapes are skipped. */
export function templateAt(text: string, pos: number): Reference | null {
  const start = text.lastIndexOf('\n', pos - 1) + 1, endOfLine = text.indexOf('\n', pos);
  const line = text.slice(start, endOfLine < 0 ? text.length : endOfLine), at = pos - start;
  let best: Reference | null = null;
  for (let i = 0; i < line.length - 1; i++) {
    if (line[i] !== '$' || line[i + 1] !== '{') continue;
    let dollars = 0;
    for (let j = i - 1; j >= 0 && line[j] === '$'; j--) dollars++;
    if (dollars % 2) continue;
    let depth = 0, close = -1;
    for (let j = i + 1; j < line.length; j++) { if (line[j] === '{') depth++; else if (line[j] === '}' && --depth === 0) { close = j; break; } }
    if (close < 0 || at < i || at > close) continue;
    const inner = line.slice(i + 2, close).trim();
    const from = start + i, to = start + close + 1;
    const name = inner.match(/^[A-Za-z_][\w.-]*$/)?.[0];
    const call = inner.match(/^([A-Za-z_]\w*)\s*\(/)?.[1];
    if (name) best = {kind: 'variable', name, from, to};
    else if (call) best = {kind: 'function', name: call, from, to};
    else if (inner.startsWith('=')) best = {kind: 'expression', name: inner.slice(1).trim(), from, to};
  }
  return best;
}

/** What a scalar at `path` refers to, from REFERENCE_KEYS, or null. */
export function refKindFor(path: Path): RefKind | null {
  const last = path.at(-1), owner = typeof last === 'number' ? path.at(-2) : last;
  if (typeof owner !== 'string') return null;
  if (typeof last === 'string' && FREE_MAPS.has(String(path.at(-2)))) return null;
  if (typeof last === 'number' && FLOW_LIST_KEYS.has(owner) && path[0] === 'tests') return 'flow';
  if (typeof last === 'number' && owner === 'files' && path[0] === 'profiles') return 'file';
  if (owner === 'variable' && typeof last === 'string' && (path.at(-2) === 'in' || path.at(-2) === 'from')) return 'variable';
  return REFERENCE_KEYS[owner] ?? null;
}

/** The reference under `pos`: a `${...}` template, or a value that names something. */
export function referenceAt(text: string, pos: number): Reference | null {
  const hit = nodeAt(text, pos);
  if (!hit || !hit.node.range) return null;
  const template = templateAt(text, pos);
  if (template && template.from >= hit.node.range[0] && template.to <= hit.node.range[1] + 1) return template;
  if (hit.key || !isScalar(hit.node) || hit.node.value === null || hit.node.value === '') return null;
  const kind = refKindFor(hit.path);
  // A project's `include: [flows/, flows/*.yaml]`: a folder or a pattern is no file to open.
  if (hit.path.length === 2 && hit.path[0] === 'include' && isPatternOrFolder(String(hit.node.value))) return null;
  return kind ? {kind, name: kind === 'file' ? normalizePath(String(hit.node.value)) : String(hit.node.value), from: hit.node.range[0], to: hit.node.range[1]} : null;
}

/** The 1-based line of an offset in `text`, by binary search over the line starts. */
function lineFinder(text: string): (offset: number) => number {
  let starts: number[] | null = null;
  return (offset) => {
    if (!starts) { starts = [0]; for (let i = text.indexOf('\n'); i >= 0; i = text.indexOf('\n', i + 1)) starts.push(i + 1); }
    let low = 0, high = starts.length - 1;
    while (low < high) { const mid = (low + high + 1) >> 1; if (starts[mid] <= offset) low = mid; else high = mid - 1; }
    return low + 1;
  };
}
/** Nodes at a LOCATIONS path, with the keys `*` matched. */
function nodesAt(node: unknown, pattern: readonly string[], matched: string[] = []): {node: unknown; matched: string[]}[] {
  if (!pattern.length) return [{node, matched}];
  if (!isMap(node)) return [];
  const [head, ...rest] = pattern;
  return node.items.flatMap((pair) => {
    const key = isScalar(pair.key) ? String(pair.key.value) : '';
    return head === '*' || head === key ? nodesAt(pair.value, rest, head === '*' ? [...matched, key] : matched) : [];
  });
}
const text = (node: unknown): string | undefined => isScalar(node) && node.value !== null ? String(node.value) : undefined;
const pairsOf = (node: unknown): [string, string][] => isMap(node) ? node.items.map((h) => [String(text(h.key) ?? ''), String(text(h.value) ?? '')] as [string, string]) : [];
/** A request's name in the results: `name`, else its path as written without the query string,
 * else the part of `url` after the host. */
export function requestName(name?: string, path?: string, url?: string): string {
  if (name) return name;
  let written = path ?? '';
  if (path === undefined || path === '') {
    written = url ?? '';
    const scheme = written.indexOf('://');
    if (scheme >= 0) {
      const rest = written.slice(scheme + 3);
      const i = outsideBraces(rest, '/?');
      written = i < 0 ? '/' : rest.slice(i);
    }
  }
  const query = outsideBraces(written, '?');
  return (query < 0 ? written : written.slice(0, query)) || (path || url ? '/' : '');
}
/** Where one of `stop` first occurs outside `${...}`, or -1 (as the Rust outside_braces). */
function outsideBraces(text: string, stop: string): number {
  let depth = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === '{') depth++;
    else if (c === '}') depth = Math.max(0, depth - 1);
    else if (depth === 0 && stop.includes(c)) return i;
  }
  return -1;
}
/** The id of an item stored one per file: the file name without its extension. */
const idOf = (file: string) => file.slice(file.lastIndexOf('/') + 1).replace(/\.ya?ml$/i, '');
/** What a project file other than the manifest defines as a whole, by its `$schema` line or
 * its folder (as the engine decides it). */
function wholeFileKind(file: string, source: string): 'flow' | 'sharedBlock' | 'headerSet' | null {
  if (!file) return null;
  const kind = fileKind(file, source);
  return kind === 'flow' ? 'flow' : kind === 'fragment' ? 'sharedBlock' : kind === 'headers' ? 'headerSet' : null;
}
const scriptNames = (code: string) => [...code.matchAll(/vars\.(?:set|put|putObject)\(\s*["'`]([^"'`]+)["'`]/g)].map((m) => m[1]);
const EXTRACTORS = ['regex', 'jsonpath', 'header', 'css', 'xpath', 'boundary', 'from'];

const csvColumns = (data: string, delimiter: string) =>
  (data.split(/\r?\n/, 1)[0] ?? '').split(delimiter).map((c) => c.trim().replace(/^"(.*)"$/, '$1')).filter(Boolean);
/** The variables of a profile value file, named by their path as `db.host` (as the engine's
 * values.rs reads them; XML is read roughly: leaf elements under the root). */
export function valueFile(path: string, data: string): [string, string][] {
  const out: [string, string][] = [];
  if (/\.xml$/i.test(path)) {
    const stack: {tag: string; children: boolean; text: string}[] = [];
    const name = (tag: string) => [...stack.slice(1).map((e) => e.tag), tag].join('.');
    const cleaned = data.replace(/<\?[\s\S]*?\?>|<!--[\s\S]*?-->|<!DOCTYPE[^>]*>/g, '').replace(/<!\[CDATA\[([\s\S]*?)\]\]>/g, '$1');
    for (const m of cleaned.matchAll(/<(\/?)(?:[\w.-]+:)?([\w.-]+)[^>]*?(\/?)>|([^<]+|<(?![\w/]))/g)) {
      if (m[4] !== undefined) { if (stack.length) stack[stack.length - 1].text += m[4]; continue; }
      const [, close, tag, empty] = m;
      if (close) { const element = stack.pop(); if (element && stack.length && !element.children) out.push([name(element.tag), element.text.trim()]); continue; }
      if (stack.length) stack[stack.length - 1].children = true;
      if (empty) { if (stack.length) out.push([name(tag), '']); continue; }
      stack.push({tag, children: false, text: ''});
    }
    return out;
  }
  let root: unknown;
  try { root = parseDocument(data).toJS(); } catch { return out; }
  const walk = (value: unknown, prefix: string) => {
    if (value && typeof value === 'object' && !Array.isArray(value)) for (const [k, v] of Object.entries(value)) {
      if (v && typeof v === 'object' && !Array.isArray(v)) walk(v, `${prefix}${k}.`);
      else if (!Array.isArray(v)) out.push([prefix + k, v === null || v === undefined ? '' : String(v)]);
    }
  };
  walk(root, '');
  return out;
}

/** Files a project's YAML refers to whose contents tell where variables come from: CSV files
 * without `variables`, and script files. */
export function contentFiles(yaml: Record<string, string>): string[] {
  const wanted = new Set<string>();
  for (const [file, source] of Object.entries(yaml)) for (const name of wantedBy(file, source)) wanted.add(name);
  return [...wanted];
}

/** The content files one YAML text names (see `contentFiles`). */
function wantedBy(file: string, source: string): string[] {
  const cached = wanted.get(file, source);
  if (cached) return cached;
  const found = new Set<string>();
  const walk = (node: unknown, key = '') => {
    if (isMap(node)) {
      if (key === 'csv' && !node.get('variables', true) && text(node.get('file', true))) found.add(normalizePath(text(node.get('file', true))!));
      if (key === 'script' && text(node.get('file', true))) found.add(normalizePath(text(node.get('file', true))!));
      for (const pair of node.items) walk(pair.value, isScalar(pair.key) ? String(pair.key.value) : '');
    } else if (isSeq(node)) node.items.forEach((item) => walk(item));
  };
  try {
    const doc = parsed(source);
    walk(doc.contents);
    for (const pattern of LOCATIONS.valueFiles) for (const {node} of nodesAt(doc.contents, pattern)) if (isSeq(node)) for (const item of node.items) {
      const path = text(item) ?? (isMap(item) ? text(item.get('file', true)) : undefined);
      if (path) found.add(normalizePath(path));
    }
  } catch { /* unreadable file */ }
  const list = [...found];
  wanted.set(file, source, list);
  return list;
}

/** What was learnt from each file, for its latest text only: an edit replaces what the file's
 * previous text gave rather than adding to it. The texts kept stay under `limit` characters
 * (the least recently used files go first). */
export class LatestByFile<V> {
  private entries = new Map<string, {source: string; value: V; size: number}>();
  private total = 0;
  private limit: number;
  private sizeOf: (source: string, value: V) => number;
  constructor(limit: number, sizeOf: (source: string, value: V) => number = (source) => source.length) { this.limit = limit; this.sizeOf = sizeOf; }
  get(file: string, source: string): V | undefined {
    const entry = this.entries.get(file);
    if (!entry || entry.source !== source) return undefined;
    this.entries.delete(file); this.entries.set(file, entry);
    return entry.value;
  }
  set(file: string, source: string, value: V): void {
    this.drop(file);
    const size = this.sizeOf(source, value);
    this.entries.set(file, {source, value, size});
    this.total += size;
    while (this.total > this.limit && this.entries.size > 1) this.drop(this.entries.keys().next().value!);
  }
  private drop(file: string) {
    const entry = this.entries.get(file);
    if (entry) { this.total -= entry.size; this.entries.delete(file); }
  }
  clear(): void { this.entries.clear(); this.total = 0; }
  get size(): number { return this.entries.size; }
  /** Characters of text held. */
  get chars(): number { return this.total; }
}

// What the index learnt from each file's text, kept while the text stays the same: re-indexing
// after an edit reads only the edited file again.
const KEEP_CHARS = 48_000_000;
const wanted = new LatestByFile<string[]>(KEEP_CHARS);
type FileIndex = {definitions: Definition[]; unreadCsv: Definition[]; uses: [string, string | undefined][]};
const indexed = new LatestByFile<FileIndex>(KEEP_CHARS);

/** All definitions in a project: `yaml` maps each YAML file (relative path; '' is the plan or
 * manifest) to its text, `contents` other files (CSV, scripts) that could be read. */
export function buildIndex(yaml: Record<string, string>, contents: Record<string, string> = {}): ProjectIndex {
  const definitions: Definition[] = [], unreadCsv: Definition[] = [];
  for (const [file, source] of Object.entries(yaml)) {
    let found = indexed.get(file, source);
    // A file's definitions also depend on the CSV and script files it names.
    if (!found || found.uses.some(([path, data]) => contents[path] !== data)) {
      found = indexFile(file, source, contents);
      indexed.set(file, source, found);
    }
    definitions.push(...found.definitions);
    unreadCsv.push(...found.unreadCsv);
  }
  return {files: yaml, definitions, unreadCsv};
}

/** The definitions in one YAML file; `uses` are the other files it read from `all`. */
function indexFile(file: string, source: string, all: Record<string, string>): FileIndex {
  const definitions: Definition[] = [], unreadCsv: Definition[] = [];
  const uses = new Map<string, string | undefined>();
  const contents = new Proxy(all, {get: (target, path) => { if (typeof path !== 'string') return undefined; const data = Object.hasOwn(target, path) ? target[path] : undefined; uses.set(path, data); return data; }});
  const finish = (): FileIndex => ({definitions, unreadCsv, uses: [...uses]});
  {
    let doc;
    try { doc = parsed(source); } catch { return finish(); }
    const lineOf = lineFinder(source);
    const at = (node: any, extra: Partial<Definition> & {kind: RefKind; name: string}): Definition => {
      const [from, to] = node?.range ?? [0, 0];
      return {file, from, to, line: lineOf(from), ...extra};
    };
    // A header set file is a plain mapping of header name to value: nothing else in it.
    const whole = wholeFileKind(file, source);
    if (whole === 'headerSet') {
      definitions.push(at(doc.contents, {kind: 'headerSet', name: idOf(file), headers: pairsOf(doc.contents), detail: file}));
      return finish();
    }
    if (whole) definitions.push(at(doc.contents, {kind: whole, name: idOf(file), value: whole === 'flow' && isMap(doc.contents) ? text(doc.contents.get('name', true)) : undefined, detail: file}));
    for (const kind of ['headerSet', 'sharedBlock', 'flow', 'profile'] as const) {
      for (const pattern of LOCATIONS[kind]) for (const {node} of nodesAt(doc.contents, pattern)) {
        if (!isMap(node)) continue;
        for (const pair of node.items) {
          const name = text(pair.key);
          if (!name) continue;
          const headers = kind === 'headerSet' ? pairsOf(pair.value) : undefined;
          // A flow shows its display name, a profile its base URL.
          const value = !isMap(pair.value) ? undefined
            : kind === 'flow' ? text(pair.value.get('name', true))
            : kind === 'profile' ? text(pair.value.getIn(['http', 'baseUrl'], true)) : undefined;
          definitions.push(at(pair.key, {kind, name, headers, value, detail: pattern.join('.')}));
        }
      }
    }
    for (const pattern of LOCATIONS.variables) for (const {node, matched} of nodesAt(doc.contents, pattern)) {
      if (!isMap(node)) continue;
      for (const pair of node.items) {
        const name = text(pair.key);
        if (name) definitions.push(at(pair.key, {kind: 'variable', name, source: 'profile', value: text(pair.value) ?? '', profile: matched[0], detail: pattern.join('.')}));
      }
    }
    for (const pattern of LOCATIONS.overrideVariables) for (const {node, matched} of nodesAt(doc.contents, pattern)) {
      const flow = matched[0] ?? (whole === 'flow' ? idOf(file) : undefined);
      if (!isMap(node) || !flow) continue;
      for (const pair of node.items) {
        const name = text(pair.key);
        if (name) definitions.push(at(pair.key, {kind: 'variable', name, source: 'override', value: text(pair.value) ?? '', flow, detail: 'overrides.variables'}));
      }
    }
    for (const pattern of LOCATIONS.valueFiles) for (const {node, matched} of nodesAt(doc.contents, pattern)) {
      if (!isSeq(node)) continue;
      for (const item of node.items) {
        const mapping = isMap(item), anchor = mapping ? item.get('file', true) : item;
        const path = normalizePath(text(anchor) ?? '');
        if (!path) continue;
        const extra = {profile: matched[0], detail: path};
        if (contents[path] === undefined) { if (mapping || /\.csv$/i.test(path)) unreadCsv.push(at(anchor, {kind: 'variable', name: '', source: 'csv', ...extra})); continue; }
        if (mapping || /\.csv$/i.test(path)) {
          const delimiter = (mapping ? text(item.get('delimiter', true)) : undefined) ?? ',';
          for (const column of csvColumns(contents[path], delimiter)) definitions.push(at(anchor, {kind: 'variable', name: column, source: 'csv', ...extra}));
        } else for (const [name, value] of valueFile(path, contents[path])) definitions.push(at(anchor, {kind: 'variable', name, source: 'profileFile', value, ...extra}));
      }
    }
    const variable = (node: any, source: VarSource, extra: Partial<Definition> = {}) => { const name = text(node); if (name) definitions.push(at(node, {kind: 'variable', name, source, ...extra})); };
    const walk = (node: unknown, owner?: any) => {
      if (isSeq(node)) { node.items.forEach((item) => walk(item)); return; }
      if (!isMap(node)) return;
      for (const pair of node.items) {
        const key = text(pair.key) ?? '', value: any = pair.value;
        if (key === 'set' && isMap(value)) for (const p of value.items) variable(p.key, 'set', {value: text(p.value) ?? (p.value ? String(p.value) : '')});
        if (key === 'extract' && isMap(value)) for (const p of value.items) {
          const how = isMap(p.value) ? EXTRACTORS.map((k) => [k, (p.value as any).get(k, true)]).find(([, v]) => v !== undefined) : undefined;
          const request = requestName(text(node.get('name', true)), text(node.get('path', true)), text(node.get('url', true)));
          variable(p.key, 'extract', {detail: how ? `${how[0]}: ${text(how[1]) ?? String(how[1])}` : undefined, value: request});
        }
        if (key === 'csv' && isMap(value)) {
          const file = normalizePath(text(value.get('file', true)) ?? '');
          const names = value.get('variables', true);
          if (isSeq(names)) names.items.forEach((n) => variable(n, 'csv', {detail: file}));
          else if (contents[file] !== undefined) {
            for (const column of csvColumns(contents[file], text(value.get('delimiter', true)) ?? ','))
              definitions.push(at(value.get('file', true), {kind: 'variable', name: column, source: 'csv', detail: file}));
          } else if (file) unreadCsv.push(at(value.get('file', true), {kind: 'variable', name: '', source: 'csv', detail: file}));
        }
        if (key === 'forEach' && isMap(value)) variable(value.get('as', true), 'loop', {detail: 'forEach'});
        if (key === 'repeat' && isMap(value)) variable(value.get('index', true), 'loop', {detail: 'repeat index'});
        if (key === 'counter' && isMap(value)) variable(value.get('variable', true), 'counter', {detail: 'counter'});
        if (key === 'random' && isMap(value) && value.get('variable', true)) variable(value.get('variable', true), 'random', {detail: 'random number'});
        if (key === 'script' && isMap(value)) {
          const inline = text(value.get('inline', true)), scriptFile = text(value.get('file', true));
          const code = inline ?? (scriptFile ? contents[normalizePath(scriptFile)] : undefined) ?? '';
          const anchor = value.get(inline !== undefined ? 'inline' : 'file', true);
          for (const name of new Set(scriptNames(code))) definitions.push(at(anchor, {kind: 'variable', name, source: 'script', detail: scriptFile ? normalizePath(scriptFile) : 'inline script'}));
        }
        walk(value, owner);
      }
    };
    walk(doc.contents);
  }
  return finish();
}

/** Where `ref` is defined, the definitions in `current` (the open file) first. */
export function definitionsOf(index: ProjectIndex, ref: Reference, current = ''): Definition[] {
  let found: Definition[];
  if (ref.kind === 'file') found = [{kind: 'file', name: ref.name, file: ref.name, from: 0, to: 0, line: 1}];
  else if (ref.kind === 'function' || ref.kind === 'expression') found = [];
  else {
    found = index.definitions.filter((d) => d.kind === ref.kind && d.name === ref.name);
    // `name_3`, `name_count`, `name_matchNr` come from an extractor with `which: all`.
    const base = ref.name.match(/^(.+)_(\d+|count|matchNr)$/)?.[1];
    if (!found.length && ref.kind === 'variable' && base) found = index.definitions.filter((d) => d.kind === 'variable' && d.source === 'extract' && d.name === base);
  }
  return [...found.filter((d) => d.file === current), ...found.filter((d) => d.file !== current)];
}

/** Names of one kind defined anywhere in the index, for completion. */
export function namesOf(index: ProjectIndex, kind: RefKind): string[] {
  return [...new Set(index.definitions.filter((d) => d.kind === kind).map((d) => d.name))].sort();
}

/** How the editor reaches the other files of a project. App.svelte provides it. */
export type EditorProject = {
  /** The open file, relative to the project folder; '' is the plan / breaktest.yaml. */
  file: string;
  /** Project files (relative paths), YAML and other. */
  files: string[];
  /** Name shown for file ''. */
  mainLabel?: string;
  read(file: string): Promise<string>;
  /** What identifies a file's saved content (its path, size and time of change), when known:
   * a file whose stamp did not change is not read again. Files with unsaved text have none. */
  stamp?(file: string): string | undefined;
  /** Shows `file` at `line` (1-based): another YAML file in the editor, or a data/script file. */
  open(file: string, line: number): void | Promise<void>;
};

/** Whether a project file is YAML the plan is made of: the plan itself, and the flows, shared
 * header sets and transactions its `include` list (`entries`) covers. */
export const isPlanYaml = (file: string, entries: string[]) => file === '' || (/\.ya?ml$/i.test(file) && includeCovers(entries, file));

/** `include`d YAML files a project's YAML names. */
function includes(yaml: Record<string, string>): string[] {
  const found = new Set<string>();
  for (const source of Object.values(yaml)) for (const m of source.matchAll(/^[ \t-]*include:\s*['"]?([^'"#\n]+?\.ya?ml)['"]?\s*(?:#.*)?$/gm)) found.add(normalizePath(m[1]));
  return [...found];
}

/** Files read from disk: the text of each file at its latest stamp. */
const reads = new LatestByFile<string>(KEEP_CHARS, (_stamp, text) => text.length);
async function readStamped(project: EditorProject, file: string): Promise<string> {
  const stamp = project.stamp?.(file);
  if (stamp === undefined) return project.read(file);
  const known = reads.get(file, stamp);
  if (known !== undefined) return known;
  const text = await project.read(file);
  reads.set(file, stamp, text);
  return text;
}

/** Forgets what the index learnt from files: when a plan closes or another opens. */
export function clearProjectIndex(): void {
  wanted.clear(); indexed.clear(); reads.clear();
}

/** How much the index keeps (tests). */
export function projectIndexSize(): {files: number; chars: number} {
  return {files: wanted.size + indexed.size + reads.size, chars: wanted.chars + indexed.chars + reads.chars};
}

/** Reads what the index needs: the plan's YAML files and what they include, then the CSV,
 * value and script files they name. */
export async function loadIndex(project: EditorProject | undefined, current: string): Promise<ProjectIndex> {
  const file = project?.file ?? '';
  const yaml: Record<string, string> = {[file]: current};
  const contents: Record<string, string> = {};
  if (project) {
    const read = async (names: string[], into: Record<string, string>) => {
      await Promise.all(names.filter((f) => into[f] === undefined).map(async (f) => { try { into[f] = await readStamped(project, f); } catch { /* skipped */ } }));
    };
    // The manifest says which files belong to the project: nothing else is read.
    await read([''], yaml);
    const entries = includeEntries(yaml[''] ?? '');
    await read(project.files.filter((f) => isPlanYaml(f, entries)), yaml);
    for (let depth = 0; depth < 3; depth++) await read(includes(yaml), yaml);
    await read(contentFiles(yaml), contents);
  }
  return buildIndex(yaml, contents);
}
