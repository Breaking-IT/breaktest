export function bodyFormat(body: string, headers: string): string | null {
  const type = headers.match(/^content-type:\s*([^;\r\n]+)/im)?.[1].toLowerCase() ?? '';
  if (/json/.test(type) || /^[\s]*[\[{]/.test(body)) return 'json';
  if (/html/.test(type) || /^\s*<!doctype html|^\s*<html/i.test(body)) return 'html';
  if (/javascript|ecmascript/.test(type)) return 'babel';
  if (/css/.test(type)) return 'css';
  if (/x-www-form-urlencoded/.test(type)) return 'form';
  return null;
}

/** A piece of a laid-out body that stands for a piece of the raw body: `length` characters at
 * `at` in the laid-out text for `rawLength` characters at `raw`. Pieces of equal length are the
 * same text; others (a decoded `%C3%A9`) only as a whole. */
export type Piece = { at: number; length: number; raw: number; rawLength: number };
/** A body laid out for reading, with where each part of it is in the raw body; `pieces` is in
 * order in both texts. Text between pieces is layout only. */
export type Laid = { text: string; pieces: Piece[] };

/** JSON laid out as `JSON.stringify(value, null, 2)` does, but from the raw tokens: keys keep
 * their order, strings their escapes and numbers their spelling, so each value reads as it is in
 * the body. Throws when the text is not JSON. */
export function prettyJson(raw: string): Laid {
  let at = 0, out = '';
  const pieces: Piece[] = [];
  const fail = (): never => { throw new SyntaxError('The body is not valid JSON.'); };
  const space = () => { while (at < raw.length && (raw[at] === ' ' || raw[at] === '\t' || raw[at] === '\n' || raw[at] === '\r')) at++; };
  const STRING = /"(?:[^"\\\u0000-\u001f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"/y;
  const NUMBER = /-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/y;
  const LITERAL = /true|false|null/y;
  const emit = (length: number) => { pieces.push({ at: out.length, length, raw: at, rawLength: length }); out += raw.slice(at, at + length); at += length; };
  const token = (pattern: RegExp) => { pattern.lastIndex = at; const match = pattern.exec(raw); if (!match) fail(); emit(match![0].length); };
  const value = (depth: number) => {
    space();
    const c = raw[at];
    if (c === '{' || c === '[') {
      const close = c === '{' ? '}' : ']';
      emit(1); space();
      if (raw[at] === close) { emit(1); return; }
      const inner = '  '.repeat(depth + 1);
      for (;;) {
        out += `\n${inner}`;
        space();
        if (c === '{') {
          if (raw[at] !== '"') fail();
          token(STRING); space();
          if (raw[at] !== ':') fail();
          emit(1); out += ' ';
        }
        value(depth + 1); space();
        if (raw[at] === ',') { emit(1); continue; }
        if (raw[at] !== close) fail();
        out += `\n${'  '.repeat(depth)}`;
        emit(1);
        return;
      }
    }
    if (c === '"') token(STRING);
    else if (c === '-' || (c >= '0' && c <= '9')) token(NUMBER);
    else token(LITERAL);
  };
  value(0); space();
  if (at < raw.length) fail();
  return { text: out, pieces };
}

/** Form data as `key = value` lines, decoded as URLSearchParams decodes it; each decoded
 * character stands for its raw spelling (`+`, `%20`, a run of `%XX` for one UTF-8 character). */
export function prettyForm(raw: string): Laid {
  let out = '';
  const pieces: Piece[] = [];
  const part = (from: number, to: number) => {
    for (let at = from; at < to;) {
      if (raw[at] === '+') { pieces.push({ at: out.length, length: 1, raw: at, rawLength: 1 }); out += ' '; at++; continue; }
      const byte = raw[at] === '%' && /^[0-9a-fA-F]{2}$/.test(raw.slice(at + 1, at + 3)) ? parseInt(raw.slice(at + 1, at + 3), 16) : -1;
      if (byte < 0) {
        const one = String.fromCodePoint(raw.codePointAt(at)!);
        pieces.push({ at: out.length, length: one.length, raw: at, rawLength: one.length }); out += one; at += one.length; continue;
      }
      // One UTF-8 character: the lead byte says how many `%XX` follow it.
      const count = byte >= 0xf0 ? 4 : byte >= 0xe0 ? 3 : byte >= 0xc0 ? 2 : 1;
      const bytes: number[] = [];
      let end = at;
      while (bytes.length < count && end < to && raw[end] === '%' && /^[0-9a-fA-F]{2}$/.test(raw.slice(end + 1, end + 3))) { bytes.push(parseInt(raw.slice(end + 1, end + 3), 16)); end += 3; }
      const text = new TextDecoder().decode(new Uint8Array(bytes));
      pieces.push({ at: out.length, length: text.length, raw: at, rawLength: end - at }); out += text; at = end;
    }
  };
  let start = 0, first = true;
  for (const segment of raw.split('&')) {
    const from = start;
    start += segment.length + 1;
    if (!segment) continue;
    if (!first) out += '\n';
    first = false;
    const eq = segment.indexOf('=');
    part(from, eq < 0 ? from + segment.length : from + eq);
    out += ' = ';
    if (eq >= 0) part(from + eq + 1, from + segment.length);
  }
  return { text: out, pieces };
}

/** The raw offsets of `start`–`end` of a laid-out body: the layout text at its edges left out,
 * a piece that is not the same text taken whole. Null when only layout is selected. */
export function toRaw(laid: Laid, start: number, end: number): { start: number; end: number } | null {
  const { pieces } = laid;
  // The first piece that ends after `start`, and the last that starts before `end`.
  let lo = 0, hi = pieces.length;
  while (lo < hi) { const mid = (lo + hi) >> 1; if (pieces[mid].at + pieces[mid].length <= start) lo = mid + 1; else hi = mid; }
  const first = pieces[lo];
  lo = 0; hi = pieces.length;
  while (lo < hi) { const mid = (lo + hi) >> 1; if (pieces[mid].at < end) lo = mid + 1; else hi = mid; }
  const last = pieces[lo - 1];
  if (!first || !last || first.at >= end || last.at + last.length <= start) return null;
  const same = (piece: Piece) => piece.length === piece.rawLength;
  const from = start <= first.at ? first.raw : same(first) ? first.raw + (start - first.at) : first.raw;
  const to = end >= last.at + last.length ? last.raw + last.rawLength : same(last) ? last.raw + (end - last.at) : last.raw + last.rawLength;
  return to > from ? { start: from, end: to } : null;
}

/** The body laid out for reading, with the map back to the raw body when the layout keeps one
 * (JSON and form data; the other formats are laid out by Prettier, without one). */
export async function layOutBody(body: string, headers: string): Promise<{ text: string; laid: Laid | null }> {
  const parser = bodyFormat(body, headers);
  if (parser === 'json') { const laid = prettyJson(body); return { text: laid.text, laid }; }
  if (parser === 'form') { const laid = prettyForm(body); return { text: laid.text, laid }; }
  if (!parser) throw new Error('Formatting is available for JSON, HTML, JavaScript, CSS and form data.');
  const [{ format }, babel, estree, html, postcss] = await Promise.all([
    import('prettier/standalone'), import('prettier/plugins/babel'), import('prettier/plugins/estree'), import('prettier/plugins/html'), import('prettier/plugins/postcss'),
  ]);
  return { text: await format(body, { parser, plugins: [babel.default, estree.default, html.default, postcss.default], printWidth: 100 }), laid: null };
}

/** `pieces` as four numbers each (`at`, `length`, `raw`, `rawLength`), to send between threads
 * as one buffer instead of millions of objects. */
export function packPieces(pieces: readonly Piece[]): Int32Array {
  const packed = new Int32Array(pieces.length * 4);
  pieces.forEach((p, i) => { packed[i * 4] = p.at; packed[i * 4 + 1] = p.length; packed[i * 4 + 2] = p.raw; packed[i * 4 + 3] = p.rawLength; });
  return packed;
}
/** Packed pieces read as a list of pieces: each is made when it is read (`toRaw` reads a few). */
export function unpackPieces(packed: Int32Array): Piece[] {
  const count = packed.length / 4;
  return new Proxy([] as Piece[], {
    get(target, key) {
      if (key === "length") return count;
      if (typeof key === "string" && /^\d+$/.test(key)) {
        const i = Number(key);
        return i < count ? { at: packed[i * 4], length: packed[i * 4 + 1], raw: packed[i * 4 + 2], rawLength: packed[i * 4 + 3] } : undefined;
      }
      return Reflect.get(target, key);
    },
  });
}

/** What `layOutOffThread` asks of the worker: the body laid out (`pretty`) or as JSON (`json`). */
export type LayoutJob = { body: string; headers: string; json: boolean };
export type LayoutAnswer = { text: string; pieces: Int32Array | null } | { error: string };
/** Does a job of the worker: what it answers. */
export async function layOut(job: LayoutJob): Promise<LayoutAnswer> {
  try {
    const result = job.json ? (() => { const laid = prettyJson(job.body); return { text: laid.text, laid }; })() : await layOutBody(job.body, job.headers);
    return { text: result.text, pieces: result.laid ? packPieces(result.laid.pieces) : null };
  } catch (error) {
    return { error: error instanceof Error ? error.message : String(error) };
  }
}

/** Lays out a body in a worker, so the window goes on while a large body is formatted; without
 * workers, here. `cancel` ends the worker and the result never comes. */
export function layOutOffThread(job: LayoutJob): { result: Promise<{ text: string; laid: Laid | null }>; cancel: () => void } {
  let worker: Worker | null = null;
  const answered = (answer: LayoutAnswer) => {
    if ("error" in answer) throw new Error(answer.error);
    return { text: answer.text, laid: answer.pieces ? { text: answer.text, pieces: unpackPieces(answer.pieces) } : null };
  };
  if (typeof Worker === "undefined") return { result: layOut(job).then(answered), cancel: () => {} };
  const result = new Promise<LayoutAnswer>((resolve, reject) => {
    worker = new Worker(new URL("./format-body.worker.ts", import.meta.url), { type: "module" });
    worker.onmessage = ({ data }: MessageEvent<LayoutAnswer>) => { worker?.terminate(); resolve(data); };
    worker.onerror = (event) => { worker?.terminate(); reject(new Error(event.message || "The body could not be formatted.")); };
    worker.postMessage(job);
  }).then(answered);
  return { result, cancel: () => worker?.terminate() };
}

export async function formatBody(body: string, headers: string): Promise<string> {
  return (await layOutBody(body, headers)).text;
}
