// Request ids (`id: api-csrf`, or the old `rec: h3b0`) of requests imported from a HAR: which text the
// YAML editor hides while "Show recording ids" is off. Which keys are ids comes from the parsed
// document (an `id` or `rec` key of a request step, never another `id`); how much text around such a key is hidden is read from the
// text next to it, so a key found by the last parse can be followed through edits until the next
// parse. Plain data, tested without an editor; yaml-rec-hide.ts makes it decorations.
import {isMap, isScalar, isSeq, type Document} from 'yaml';
import {parsed} from './yaml-cache.ts';

/** A recording id found by a parse: where its `id` (or `rec`) key starts, where the `request` key of its
 * step starts, and whether it is written in a flow mapping (`{…, id: c7d2}`). */
export type RecKey = {key: number; owner: number; flow: boolean};

/** Hidden text for one recording id.
 * - `from`..`to` is what is not shown. A block `id` line is hidden with the line break before
 *   it (`from` is the end of the line above, `to` the end of the `id` line), so the line above
 *   keeps its own line number and the line below too. In a flow mapping one separator goes with
 *   it: `, id: c7d2` (after another entry) or `id: c7d2, ` (the first entry).
 * - `end` is where the cursor may stand again after it: past the line break that follows a
 *   block line, `to` otherwise. The editor treats `from`..`end` as one atomic step.
 * - `safe` is the side where typing goes into the visible text next to it, not into the id:
 *   `from` for a block line and a later flow entry, `to` for a first flow entry, `none` for a
 *   flow mapping that holds only the id. */
export type HiddenSpan = {from: number; to: number; end: number; key: number; owner: number; flow: boolean; safe: 'from' | 'to' | 'none'};

/** Read access to a text: a string, or a CodeMirror document (`sliceString`). */
export type Source = {length: number; slice(from: number, to: number): string};
export const stringSource = (text: string): Source => ({length: text.length, slice: (from, to) => text.slice(from, to)});

// Sequences whose items are steps.
const STEP_LISTS = new Set(['steps', 'then', 'else', 'setup', 'teardown', 'before', 'after']);

/** The recording ids of `text`, in text order; null when the text does not parse cleanly (the
 * caller then keeps what it had, never guesses). */
export function recKeys(text: string, doc: Document.Parsed = parsed(text)): RecKey[] | null {
  if (doc.errors.length) return null;
  const out: RecKey[] = [];
  function step(item: unknown) {
    if (!isMap(item)) return;
    for (const pair of item.items) {
      if (!isScalar(pair.key) || pair.key.value !== 'request' || !pair.key.range) continue;
      const request = pair.value;
      if (!isMap(request)) continue;
      for (const field of request.items) {
        if (!isScalar(field.key) || (field.key.value !== 'id' && field.key.value !== 'rec') || !field.key.range) continue;
        // An id is a short text; a null, list or mapping is not one and stays visible.
        if (!isScalar(field.value) || field.value.value === null || typeof field.value.value === 'object') continue;
        out.push({key: field.key.range[0], owner: pair.key.range[0], flow: !!request.flow});
      }
    }
    walk(item, true);
  }
  function walk(node: unknown, inStep = false) {
    if (isMap(node)) {
      for (const pair of node.items) {
        const name = isScalar(pair.key) ? String(pair.key.value) : '';
        if (isSeq(pair.value) && STEP_LISTS.has(name)) pair.value.items.forEach(step);
        else if (!inStep || name !== 'request') walk(pair.value);
      }
    } else if (isSeq(node)) node.items.forEach((item) => walk(item));
  }
  // A fragment file can be a list of steps.
  if (isSeq(doc.contents)) doc.contents.items.forEach(step);
  else walk(doc.contents);
  return out.sort((a, b) => a.key - b.key);
}

const WINDOW = 400;
// A plain id in a block line: no flow indicators, no comment, nothing that makes it a mapping.
const BLOCK_LINE = /^(?:id|rec)[ \t]*:[ \t]+(?:"(?:[^"\\\r\n]|\\.)*"|'(?:[^'\r\n]|'')*'|[^\s#'"{}[\],&*!|>%@`](?:[^,{}[\]\r\n#]*?[^\s,{}[\]#])?)[ \t]*(?:#[^\r\n]*)?$/;
const FLOW_KEY = /^(?:id|rec)[ \t]*:[ \t]*/;

/** The text hidden for the `id` (or `rec`) key at `key`, or null when the text there is not (or no longer)
 * a recording id that can be hidden cleanly. Reads only the text near the key. */
export function spanAt(src: Source, key: number, owner: number, flow: boolean): HiddenSpan | null {
  if (key < 0 || key + 2 > src.length || !/^(?:id|rec)/.test(src.slice(key, key + 3))) return null;
  const before = src.slice(Math.max(0, key - WINDOW), key), after = src.slice(key, Math.min(src.length, key + WINDOW));
  return flow ? flowSpan(before, after, key, owner) : blockSpan(src, before, after, key, owner);
}

function blockSpan(src: Source, before: string, after: string, key: number, owner: number): HiddenSpan | null {
  const nl = before.lastIndexOf('\n');
  // Only spaces before the key on its line, and a line above to keep.
  if (nl < 0 || !/^ *$/.test(before.slice(nl + 1))) return null;
  const lineEnd = after.indexOf('\n');
  if (lineEnd < 0 && key + after.length < src.length) return null; // longer than the window: not an id
  let line = lineEnd < 0 ? after : after.slice(0, lineEnd);
  const cr = line.endsWith('\r') ? 1 : 0;
  line = line.slice(0, line.length - cr);
  if (!BLOCK_LINE.test(line)) return null;
  const indent = before.length - nl - 1;
  // A plain value continued on a more indented next line is longer than this line.
  if (lineEnd >= 0) {
    const next = after.slice(lineEnd + 1).match(/^( *)(\S?)/)!;
    if (next[2] && next[2] !== '#' && next[1].length > indent) return null;
  }
  const lineStart = key - indent;
  const from = lineStart - 1 - (before[nl - 1] === '\r' ? 1 : 0);
  const to = key + line.length;
  const end = lineEnd < 0 ? to : key + lineEnd + 1;
  return {from, to, end, key, owner, flow: false, safe: 'from'};
}

function flowSpan(before: string, after: string, key: number, owner: number): HiddenSpan | null {
  const head = after.match(FLOW_KEY);
  if (!head) return null;
  let at = head[0].length;
  const quote = after[at];
  if (quote === '"' || quote === "'") {
    const close = quote === '"' ? /^"(?:[^"\\]|\\.)*"/ : /^'(?:[^']|'')*'/;
    const m = after.slice(at).match(close);
    if (!m || m[0].includes('\n')) return null;
    at += m[0].length;
  } else {
    // A plain scalar in a flow mapping ends at a flow indicator, a line break or ` #`.
    const m = after.slice(at).match(/^[^\s,{}[\]#'"&*!|>%@`](?:[^,{}[\]\r\n#:]|:(?=\S)(?![,{}[\]]))*/);
    if (!m) return null;
    at += m[0].replace(/[ \t]+$/, '').length;
  }
  const valueEnd = key + at;
  // What follows the value: `,` or `}`, possibly after white space; a comment is not hidden.
  const rest = after.slice(at).match(/^\s*/)![0];
  const next = after[at + rest.length];
  if (next !== ',' && next !== '}') return null;
  // What precedes the key.
  const lead = before.match(/\s*$/)![0];
  const prev = before[before.length - lead.length - 1];
  if (prev === ',') {
    const from = key - lead.length - 1;
    return {from, to: valueEnd, end: valueEnd, key, owner, flow: true, safe: 'from'};
  }
  if (prev !== '{') return null;
  if (next === '}') return {from: key, to: valueEnd, end: valueEnd, key, owner, flow: true, safe: 'none'};
  const gap = after.slice(at + rest.length + 1).match(/^\s*/)![0];
  const to = valueEnd + rest.length + 1 + gap.length;
  return {from: key, to, end: to, key, owner, flow: true, safe: 'to'};
}

/** Every hidden span of `text` (null when it does not parse). */
export function hiddenSpans(text: string, keys: RecKey[] | null = recKeys(text)): HiddenSpan[] | null {
  if (!keys) return null;
  const src = stringSource(text);
  const out: HiddenSpan[] = [];
  for (const k of keys) { const span = spanAt(src, k.key, k.owner, k.flow); if (span) out.push(span); }
  return out;
}

/** `text` as the editor shows it with recording ids hidden (tests and previews). */
export function withoutRecordingIds(text: string, spans: HiddenSpan[] | null = hiddenSpans(text)): string {
  if (!spans) return text;
  let out = '', at = 0;
  for (const s of spans) { out += text.slice(at, s.from); at = s.to; }
  return out + text.slice(at);
}

/** Whether `from`..`to` touches hidden text (a search match inside a hidden id is skipped). */
export function touchesHidden(spans: readonly HiddenSpan[], from: number, to: number): boolean {
  let low = 0, high = spans.length;
  while (low < high) { const mid = (low + high) >> 1; if (spans[mid].to <= from) low = mid + 1; else high = mid; }
  for (let i = low; i < spans.length && spans[i].from < Math.max(to, from + 1); i++) {
    const s = spans[i];
    if (from < s.to && Math.max(to, from + 1) > s.from) return true;
  }
  return false;
}

const PREFERENCE = 'bt-show-recording-ids';
type Storage = Pick<globalThis.Storage, 'getItem' | 'setItem'>;
const store = (): Storage | undefined => { try { return globalThis.localStorage; } catch { return undefined; } };

/** Whether recording ids are shown in YAML mode (off unless turned on). */
export function showRecordingIds(storage: Storage | undefined = store()): boolean {
  try { return storage?.getItem(PREFERENCE) === '1'; } catch { return false; }
}
export function storeShowRecordingIds(on: boolean, storage: Storage | undefined = store()): void {
  try { storage?.setItem(PREFERENCE, on ? '1' : '0'); } catch { /* private window: not remembered */ }
}
