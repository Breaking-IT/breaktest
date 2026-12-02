#!/usr/bin/env node
// Builds packages/breaktest/playwright.d.ts, the Playwright types of bt's browser flows, from
// playwright-core's own declarations at the pinned release:
//
//   node tools/playwright-client/build-types.js <playwright-core 1.65.1 folder> [--docs=summary]
//
// The folder is an installed playwright-core package (it has types/types.d.ts and
// types/structs.d.ts). --docs picks what is kept of Playwright's documentation comments: `full`,
// `summary` (the first paragraph and the @param, @deprecated and @since tags; the committed
// default) or `none`. --out writes elsewhere (default: packages/breaktest/playwright.d.ts).
// The output is committed, so building bt needs neither Node nor this script.
//
// The declarations become `namespace Playwright` inside the ambient module "breaktest";
// launching, Electron, Android and the module's constants go; Node types (streams,
// `ChildProcess`, `Buffer`), the DevTools protocol's types and the DOM names Playwright refers to
// get small stand-ins (see STAND_INS), so the file needs no other package and compiles with and
// without TypeScript's DOM library. Same input, same bytes.
'use strict';
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');

const REPO = path.resolve(__dirname, '../..');

function fail(message) {
  console.error(`error: ${message}`);
  process.exit(1);
}

const args = process.argv.slice(2);
const option = name => {
  const arg = args.find(a => a.startsWith(`--${name}=`));
  return arg && arg.slice(name.length + 3);
};
const PW = args.find(a => !a.startsWith('--'));
if (!PW) fail('usage: build-types.js <playwright-core folder> [--docs=full|summary|none] [--out=<file>]');
const DOCS = option('docs') || 'summary';
if (!['full', 'summary', 'none'].includes(DOCS)) fail(`--docs is full, summary or none, not ${DOCS}`);
const OUT = path.resolve(option('out') || path.join(REPO, 'packages/breaktest/playwright.d.ts'));

// The version in crates/bt-engine/src/browser/version.rs is the one bt speaks.
const pinned = /pub const PLAYWRIGHT: &str = "([^"]+)";/.exec(
  fs.readFileSync(path.join(REPO, 'crates/bt-engine/src/browser/version.rs'), 'utf8'))?.[1];
if (!pinned) fail('crates/bt-engine/src/browser/version.rs has no PLAYWRIGHT version');
const pkg = JSON.parse(fs.readFileSync(path.join(PW, 'package.json'), 'utf8'));
if (pkg.name !== 'playwright-core' || pkg.version !== pinned)
  fail(`${PW} is ${pkg.name} ${pkg.version}, expected playwright-core ${pinned}`);
const TYPES = fs.readFileSync(path.join(PW, 'types/types.d.ts'), 'utf8').replace(/\r\n/g, '\n');
const STRUCTS = fs.readFileSync(path.join(PW, 'types/structs.d.ts'), 'utf8').replace(/\r\n/g, '\n');

// ---- a line-based reader of Playwright's generated declarations ----

/** How much `line` opens or closes `{ ( [`, outside comments and strings; `state` carries an open
 *  block comment to the next line. */
function depthOf(line, state) {
  let depth = 0;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (state.comment) {
      if (c === '*' && line[i + 1] === '/') { state.comment = false; i++; }
      continue;
    }
    if (c === '/' && line[i + 1] === '/') break;
    if (c === '/' && line[i + 1] === '*') { state.comment = true; i++; continue; }
    if (c === '"' || c === "'" || c === '`') {
      for (i++; i < line.length && line[i] !== c; i++) if (line[i] === '\\') i++;
      continue;
    }
    if ('{(['.includes(c)) depth++;
    else if ('})]'.includes(c)) depth--;
  }
  return depth;
}

/** The declarations of `lines` written at `indent`, each with the documentation comment before
 *  it: `{ doc: string[] | null, code: string[] }`. A `//` comment is an item with `comment` set. */
function items(lines, indent) {
  const out = [];
  let doc = null;
  for (let i = 0; i < lines.length;) {
    const line = lines[i];
    if (line.trim() === '') { i++; continue; }
    const rest = line.slice(indent.length);
    if (!line.startsWith(indent) || rest.startsWith(' ')) fail(`unexpected indentation at "${line}"`);
    if (rest.startsWith('/**')) {
      const start = i;
      while (!lines[i].includes('*/')) i++;
      doc = lines.slice(start, ++i);
      continue;
    }
    if (rest.startsWith('//')) {
      out.push({ doc: null, code: [], comment: line });
      doc = null;
      i++;
      continue;
    }
    const start = i, state = { comment: false };
    let depth = 0;
    for (;;) {
      if (i >= lines.length) fail(`unterminated declaration from "${lines[start]}"`);
      depth += depthOf(lines[i], state);
      const end = lines[i++].trimEnd();
      if (depth === 0 && !state.comment && (end.endsWith(';') || end.endsWith('}'))) break;
    }
    out.push({ doc, code: lines.slice(start, i) });
    doc = null;
  }
  return out;
}

const topName = code => /^(?:export\s+)?(?:declare\s+)?(?:interface|type|const|namespace|class)\s+([A-Za-z_$][\w$]*)/.exec(code[0])?.[1];
const memberName = code => /^\s*(?:readonly\s+)?([A-Za-z_$][\w$]*|\[[^\]]*\])/.exec(code[0])?.[1];

/** The members of an interface written over several lines, else null. */
function members(code) {
  if (code.length === 1) return null;
  if (!code[0].trimEnd().endsWith('{') || code[code.length - 1] !== '}')
    fail(`unexpected interface layout at "${code[0]}"`);
  return items(code.slice(1, -1), '  ');
}

// ---- what is left out or changed ----

/** Declarations of types.d.ts left out: launching browsers and servers, Electron, Android, the
 *  module's constants, the device list, and the browsers bt does not drive. */
const DROPPED = new Set([
  'chromium', 'firefox', 'webkit', 'request', 'selectors', 'devices', '_electron', '_android',
  'APIRequest', 'Selectors', 'BrowserServer', 'LaunchOptions', 'ConnectOptions', 'ConnectOverCDPOptions',
  'Devices', 'DeviceDescriptor',
  'ElectronType', 'Electron', 'ElectronApplication',
  'Android', 'AndroidDevice', 'AndroidInput', 'AndroidSocket', 'AndroidWebView', 'AndroidElementInfo',
  'AndroidSelector', 'AndroidKey',
  'FirefoxBrowser', 'WebKitBrowser',
  // Zod schemas (from the `zod` package), which nothing kept refers to.
  'ZodSchema', 'InferZodSchema',
]);
/** Members left out, by interface (`*`: of every interface). */
const DROPPED_MEMBERS = {
  // `Symbol.asyncDispose` needs `lib.esnext.disposable`; flows compile against ES2022.
  '*': ['[Symbol.asyncDispose]'],
  BrowserType: ['connect', 'connectOverCDP', 'launch', 'launchPersistentContext', 'launchServer'],
  // A Node stream.
  Download: ['createReadStream'],
};

/** Text replaced in what is kept, each expected at least once: request bodies made of Node's
 *  `ReadStream` and the DOM's `FormData`, which a flow does not have. */
const REPLACED = [
  ['multipart?: FormData|{', 'multipart?: {'],
  ['form?: { [key: string]: string|number|boolean; }|FormData;', 'form?: { [key: string]: string|number|boolean; };'],
  ['string|number|boolean|ReadStream|{', 'string|number|boolean|{'],
];

/** The payloads of `setInputFiles` and `setFiles` as bt's glue takes them
 *  (crates/bt-engine/src/script/browser.js). */
const UPLOADS = ['setInputFiles', 'setFiles'];
const UPLOAD_NOTE = 'In bt a path is read from the project folder and sent with the call; a payload\'s `buffer` is a `Uint8Array` or `ArrayBuffer`, and its `mimeType` follows from `name` when left out.';
function upload(code) {
  let n = 0;
  const out = code.map(line => line
    .replace(/^(\s*)mimeType: string;$/, (_, s) => (n++, `${s}mimeType?: string;`))
    .replace(/^(\s*)buffer: Buffer;$/, (_, s) => (n++, `${s}buffer: Uint8Array|ArrayBuffer;`)));
  if (n === 0) fail(`no upload payload in "${code[0].trim()}"`);
  return out;
}

/** `note` added to the end of the first paragraph of `doc`, where the summary keeps it. */
function withNote(doc, note) {
  if (!doc) return [`  /** ${note} */`];
  const at = doc.findIndex((l, i) => i > 0 && (/^\s*\*\s*(@.*)?$/.test(l) || l.includes('*/')));
  const indent = /^\s*/.exec(doc[0])[0];
  return [...doc.slice(0, at), `${indent} * ${note}`, ...doc.slice(at)];
}

/** Playwright's error classes are not reachable from a flow, so `errors` declares an interface. */
const ERRORS = `export namespace errors {
  /**
   * Thrown when an operation ends at its timeout, for example
   * [locator.waitFor([options])](https://playwright.dev/docs/api/class-locator#locator-wait-for) or an action with a
   * \`timeout\` option. Playwright's error classes are not reachable from a flow: test \`error.name === "TimeoutError"\`.
   */
  export interface TimeoutError extends Error {
    name: 'TimeoutError';
  }
}`.split('\n');

/** What the kept declarations name but nothing above defines. A DOM name is the DOM library's
 *  type when the project loads that library (`globalThis` then has a variable whose prototype is
 *  it), else a loose stand-in; `Buffer` is bt's (tools/playwright-client/shims/buffer.js). */
const STAND_INS = `
/**
 * A DOM node in the page, as \`evaluate\` callbacks receive it: the DOM library's \`Node\` when the project
 * loads that library, otherwise a loose stand-in whose other members are \`any\`.
 */
export type Node = typeof globalThis extends { Node: { prototype: infer T } } ? T : LooseNode;
/** A DOM element: the DOM library's \`Element\` when the project loads it, otherwise a loose stand-in. */
export type Element = typeof globalThis extends { Element: { prototype: infer T } } ? T : LooseNode;
/** An HTML element: the DOM library's \`HTMLElement\` when the project loads it, otherwise a loose stand-in. */
export type HTMLElement = typeof globalThis extends { HTMLElement: { prototype: infer T } } ? T : LooseNode;
/** An SVG element: the DOM library's \`SVGElement\` when the project loads it, otherwise a loose stand-in. */
export type SVGElement = typeof globalThis extends { SVGElement: { prototype: infer T } } ? T : LooseNode;
/** The page's \`window\`: the DOM library's \`Window\` when the project loads it, otherwise a loose stand-in. */
export type Window = typeof globalThis extends { Window: { prototype: infer T } } ? T : { [key: string]: any };
/** The page's \`document\`: the DOM library's \`Document\` when the project loads it, otherwise a loose stand-in. */
export type Document = typeof globalThis extends { Document: { prototype: infer T } } ? T : LooseNode;
/** A URL as \`waitForURL\` and route predicates receive it: the global \`URL\` when the project's library declares one. */
export type URL = typeof globalThis extends { URL: { prototype: infer T } } ? T : LooseURL;
/** Query parameters: the global \`URLSearchParams\` when the project's library declares one. */
export type URLSearchParams = typeof globalThis extends { URLSearchParams: { prototype: infer T } } ? T : LooseURL['searchParams'];
/** An abort signal (the \`signal\` option): the global \`AbortSignal\` when the project's library declares one, otherwise a loose stand-in. */
export type AbortSignal = typeof globalThis extends { AbortSignal: { prototype: infer T } } ? T : LooseAbortSignal;
/** Element types by tag name. Empty here: a tag selector types its element as any HTML or SVG element. */
export interface HTMLElementTagNameMap {}
/** SVG element types by tag name. Empty here, as \`HTMLElementTagNameMap\`. */
export interface SVGElementTagNameMap {}
/** What a DOM node has in every library; its other members are \`any\`. */
interface LooseNode {
  readonly nodeName: string;
  readonly nodeType: number;
  textContent: string | null;
  [key: string]: any;
}
/** What an abort signal has in every library; its other members are \`any\`. */
interface LooseAbortSignal {
  readonly aborted: boolean;
  readonly reason: any;
  [key: string]: any;
}
/** The members of a WHATWG URL. */
interface LooseURL {
  hash: string;
  host: string;
  hostname: string;
  href: string;
  readonly origin: string;
  password: string;
  pathname: string;
  port: string;
  protocol: string;
  search: string;
  readonly searchParams: { get(name: string): string | null; getAll(name: string): string[]; has(name: string): boolean; toString(): string };
  username: string;
  toString(): string;
  toJSON(): string;
}

/**
 * Bytes as Playwright returns them (\`screenshot()\`, \`body()\`, …): a \`Uint8Array\` with Node's \`toString\`
 * encodings. A flow cannot make one; where a method takes a \`Buffer\`, pass one Playwright returned.
 */
export interface Buffer extends Uint8Array {
  /** The bytes as UTF-8 text (the default), base64, base64url or hex. */
  toString(encoding?: 'utf8' | 'utf-8' | 'base64' | 'base64url' | 'hex'): string;
  /** \`{ type: "Buffer", data: [...] }\`, as Node writes a buffer to JSON. */
  toJSON(): { type: 'Buffer'; data: number[] };
  /** Whether both hold the same bytes. */
  equals(other: Uint8Array): boolean;
}

/**
 * The Chrome DevTools Protocol as \`CDPSession\` names it. bt does not ship the protocol's own types: event
 * payloads, parameters and results are plain objects.
 */
export namespace Protocol {
  type Events = { [event: string]: { [key: string]: any } };
  type CommandParameters = { [method: string]: { [key: string]: any } };
  type CommandReturnValues = { [method: string]: { [key: string]: any } };
}
`.split('\n');

// ---- documentation comments ----

/** `lines` (one whole comment) in the chosen documentation mode; [] drops it. */
function docComment(lines, mode) {
  if (mode === 'full') return lines;
  if (mode === 'none') return [];
  const indent = /^\s*/.exec(lines[0])[0];
  const text = lines.join('\n').replace(/^\s*\/\*\*/, '').replace(/\*\/\s*$/, '')
    .split('\n').map(l => l.replace(/^\s*\* ?/, '').trimEnd());
  while (text.length && text[0] === '') text.shift();
  const tagAt = text.findIndex(l => l.startsWith('@'));
  let first = [];
  for (const l of tagAt < 0 ? text : text.slice(0, tagAt)) { if (l === '') break; first.push(l); }
  // A paragraph that opens a code block would leave it unclosed: keep what comes before.
  const fence = first.findIndex(l => l.startsWith('```'));
  if (fence >= 0) first = first.slice(0, fence);
  const tags = [];
  if (tagAt >= 0) {
    let current = null;
    for (const l of text.slice(tagAt)) {
      if (l.startsWith('@')) {
        current = /^@(param|deprecated|since)\b/.test(l) ? [l] : null;
        if (current) tags.push(current);
      } else if (current && l !== '') current.push(l);
    }
  }
  // A @param that only names its parameter says nothing.
  const out = [...first, ...tags.filter(t => !(t.length === 1 && /^@param\s+\S+$/.test(t[0]))).flat()];
  if (!out.length) return [];
  if (out.length === 1) return [`${indent}/** ${out[0]} */`];
  return [`${indent}/**`, ...out.map(l => `${indent} * ${l}`), `${indent} */`];
}

/** Every documentation comment of `lines`, wherever it is, in the chosen mode. */
function docs(lines, mode) {
  const out = [];
  for (let i = 0; i < lines.length; i++) {
    if (!lines[i].trimStart().startsWith('/**')) { out.push(lines[i]); continue; }
    const start = i;
    while (!lines[i].includes('*/')) i++;
    out.push(...docComment(lines.slice(start, i + 1), mode));
  }
  // Where a comment went, two blank lines become one.
  return out.filter((l, i) => !(l.trim() === '' && out[i - 1] !== undefined && out[i - 1].trim() === ''));
}

// ---- assembly ----

const body = [];
// structs.d.ts: the helper types the declarations use. Playwright's internals, so not exported.
for (const item of items(STRUCTS.split('\n'), '')) {
  if (item.comment || /^import\b/.test(item.code[0])) continue;
  body.push(...(item.doc || []), item.code[0].replace(/^export /, ''), ...item.code.slice(1));
}
body.push('');

const replaced = REPLACED.map(() => 0);
const seen = new Set();
for (const item of items(TYPES.split('\n'), '')) {
  if (item.comment || /^import\b/.test(item.code[0]) || item.code[0] === 'export {};') continue;
  const name = topName(item.code);
  if (!name) fail(`unexpected declaration "${item.code[0]}"`);
  seen.add(name);
  if (DROPPED.has(name)) continue;
  if (name === 'errors') { body.push(...ERRORS, ''); continue; }
  let code = item.code;
  const list = /^(export )?interface /.test(code[0]) ? members(code) : null;
  if (list) {
    const drop = new Set([...DROPPED_MEMBERS['*'], ...(DROPPED_MEMBERS[name] || [])]);
    const kept = [];
    for (const m of list) {
      if (m.comment) continue;
      const member = memberName(m.code);
      if (!member) fail(`unexpected member "${m.code[0]}" of ${name}`);
      if (drop.has(member)) continue;
      const isUpload = UPLOADS.includes(member);
      kept.push(...((isUpload ? withNote(m.doc, UPLOAD_NOTE) : m.doc) || []), ...(isUpload ? upload(m.code) : m.code), '');
    }
    kept.pop();
    code = [code[0], ...kept, code[code.length - 1]];
  }
  code = code.map(line => REPLACED.reduce((l, [from, to], i) => {
    if (!l.includes(from)) return l;
    replaced[i]++;
    return l.split(from).join(to);
  }, line));
  body.push(...(item.doc || []), ...code, '');
}
for (const name of DROPPED) if (!seen.has(name)) fail(`${name} is not in types.d.ts any more: update DROPPED`);
REPLACED.forEach(([from], i) => { if (!replaced[i]) fail(`"${from}" is not in types.d.ts any more: update REPLACED`); });
for (const [owner, names] of Object.entries(DROPPED_MEMBERS))
  for (const member of names)
    if (owner !== '*' && !TYPES.includes(`\n  ${member}(`)) fail(`${owner}.${member} is not in types.d.ts any more`);
body.push(...STAND_INS);

const content = docs(body, DOCS).join('\n').replace(/^\n+/, '').replace(/\n+$/, '\n');
const rest = [
  '/*',
  ` * Playwright ${pinned}`,
  ' * Copyright (c) Microsoft Corporation.',
  ' *',
  ' * Licensed under the Apache License, Version 2.0 (the "License"); you may not use this',
  ' * file except in compliance with the License. You may obtain a copy of the License at',
  ' * http://www.apache.org/licenses/LICENSE-2.0, or see tools/playwright-client/LICENSE and',
  ' * NOTICE in the breaktest repository. Changed for bt: declared inside the "breaktest" module',
  ' * without launching, Electron and Android, with stand-ins for Node, DOM and DevTools protocol',
  ` * types, and with documentation comments ${DOCS === 'full' ? 'as written' : DOCS === 'summary' ? 'shortened' : 'left out'}.`,
  ' */',
  '',
  '// The types of what `vu.page()`, `vu.browserContext()` and `vu.browser()` return. A flow names',
  '// them with `import type { Playwright } from "breaktest"`, for example `Playwright.Page`.',
  'declare module "breaktest" {',
  'export namespace Playwright {',
  '',
  content + '}',
  '}',
  '',
].join('\n');
const sum = crypto.createHash('sha256').update(rest).digest('hex');
const header = [
  `// Playwright ${pinned} types for bt's browser flows. Generated; do not edit.`,
  `// Built by tools/playwright-client/build-types.js from playwright-core ${pinned}`,
  `// (types/types.d.ts, types/structs.d.ts) with --docs=${DOCS}.`,
  `// sha256 of the rest of this file: ${sum}`,
  '',
].join('\n');
fs.writeFileSync(OUT, header + rest);
console.log(`${OUT}: ${Buffer.byteLength(header + rest)} bytes`);
