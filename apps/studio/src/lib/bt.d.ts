// Types of what BreakTest Engine scripts see (`script` steps, `sample` steps, `before` and
// `after` hooks, `if`/`while` conditions and `${= ...}` expressions). Scripts run in strict
// mode on V8, one call at a time per user, under a time limit (`defaults.scripts.timeout`,
// default 5s). The standard JavaScript library (JSON, Math, Date, Map, Promise, ...) is there
// too; there is no `require`, `fetch` or timer.

/** The user's variables. Values are text; `null` / `undefined` remove the variable. */
declare const vars: {
  get(name: string): string | undefined;
  put(name: string, value: unknown): void;
  set(name: string, value: unknown): void;
  has(name: string): boolean;
  remove(name: string): void;
};

/** Writes to the run's output. `info` and `debug` only show in validation runs. */
declare const log: {
  debug(...message: unknown[]): void;
  info(...message: unknown[]): void;
  warn(...message: unknown[]): void;
  error(...message: unknown[]): void;
};

/** `console.log` and `console.info` are `log.info`; `debug`/`trace` are `log.debug`. */
declare const console: {
  log(...message: unknown[]): void;
  info(...message: unknown[]): void;
  debug(...message: unknown[]): void;
  trace(...message: unknown[]): void;
  warn(...message: unknown[]): void;
  error(...message: unknown[]): void;
};

/** Fails the step (or the request, in a hook) with `message`, and ends the script. */
declare function fail(message: string): never;

/** The virtual user running the script. */
declare const vu: {
  /** Same as `number`. */
  readonly id: number;
  /** The user's number in the run, from 1 (JMeter's thread number). */
  readonly number: number;
  /** The iteration, from 0. */
  readonly iteration: number;
  /** The name of the user's workload; empty in scenario setup and teardown. */
  readonly workload: string;
  /** When this user started. */
  readonly startedAt: Date;
};

/** The response, in an `after` hook. */
declare const response: {
  readonly status: number;
  /** The body as text (decoded). */
  readonly body: string;
  /** Header names in lower case; repeated headers are joined with ", ". */
  readonly headers: Readonly<Record<string, string>>;
  header(name: string): string | undefined;
  json(): any;
  /** Elements matching a CSS selector, in the body or in `html`. */
  select(selector: string, html?: string): { text: string; html: string }[];
  /** Response time, milliseconds. */
  readonly time: number;
  /** Time to the first byte, milliseconds. */
  readonly latency: number;
  /** Bytes received, head and body. */
  readonly size: number;
  /** Whether the request passed so far (its assertions). `false` fails it; `true` passes it
   * whatever the assertions found. */
  ok: boolean;
  /** The failure message when `ok` is set to false. */
  message: string;
};

/**
 * The request about to be sent, in a `before` hook. Its `${…}` are filled in just before the
 * first hook that uses `request`; variables set by earlier hooks reach it.
 */
declare const request: {
  method: string;
  url: string;
  body: string;
  header(name: string): string | undefined;
  setHeader(name: string, value: string): void;
  removeHeader(name: string): void;
};

/** The sample of a `sample` step (JMeter's SampleResult). */
declare const result: {
  /** The sample's name in the results; starts as the step's `name`. */
  name: string;
  /** `false` fails the sample; a thrown error does too. */
  ok: boolean;
  /** Default 200, or 500 when not ok. */
  status: number;
  message: string;
  /** Kept with the sample; its length counts as bytes received. */
  body: string;
  /** Starts the sample's clock (default: when the script starts). */
  start(): void;
  /** Stops the sample's clock (default: when the script ends). */
  end(): void;
  /** Records nothing for this sample. */
  ignore(): void;
};

/** Ends the iteration, the user or the whole test after this script. Cannot be caught. */
declare const stop: {
  iteration(): never;
  user(): never;
  test(): never;
};

/** One map for every user of the run, on every thread (JMeter's `props`). Text only. */
declare const shared: {
  get(name: string): string | undefined;
  set(name: string, value: unknown): void;
  remove(name: string): void;
};

/** Files; relative paths start at the plan's folder. */
declare const files: {
  read(path: string): string;
  /** The lines, without line ends; no empty last line. */
  lines(path: string): string[];
  /** Adds text to the end of the file (created when missing). Written on another thread. */
  append(path: string, text: string): void;
};

/** The user's cookie jar, shared with its requests. */
declare const cookies: {
  /** The value that would be sent to `url`; without `url`, the first cookie of that name. */
  get(name: string, url?: string): string | undefined;
  set(cookie: { name: string; value: string; domain: string; path?: string; secure?: boolean }): void;
  clear(): void;
};

/** Formats a date with Java pattern letters (`yyyy-MM-dd HH:mm:ss.SSS`), in local time.
 * Without a date, now. */
declare function format(date: Date | number | undefined, pattern: string): string;
/** Reads a date written in Java pattern letters; local time unless the pattern has a zone. */
declare function parseDate(text: string, pattern: string): Date;

declare function atob(data: string): string;
declare function btoa(data: string): string;

type Bytes = string | ArrayBuffer | ArrayBufferView;
type DigestName = "MD5" | "SHA-1" | "SHA-256" | "SHA-384" | "SHA-512" | string;
/** A digest of `data` (text is UTF-8): hex by default. */
declare function hash(algorithm: DigestName, data: Bytes, encoding?: "hex" | "base64"): string;
declare function hash(algorithm: DigestName, data: Bytes, encoding: "bytes"): Uint8Array;
/** HMAC of `data` with `key`. `algorithm` may also be Java's name, `HmacSHA256`. */
declare function hmac(algorithm: DigestName, key: Bytes, data: Bytes, encoding?: "hex" | "base64"): string;
declare function hmac(algorithm: DigestName, key: Bytes, data: Bytes, encoding: "bytes"): Uint8Array;

declare const crypto: {
  randomUUID(): string;
  getRandomValues<T extends Int8Array | Uint8Array | Uint8ClampedArray | Int16Array | Uint16Array | Int32Array | Uint32Array | BigInt64Array | BigUint64Array>(array: T): T;
  subtle: {
    /** Settles before the step ends. */
    digest(algorithm: DigestName | { name: DigestName }, data: Bytes): Promise<ArrayBuffer>;
  };
};

interface XmlNode {
  /** The text of the node and everything in it. */
  readonly text: string;
  /** The node as XML. */
  readonly xml: string;
  /** Nodes selected by an XPath (1.0, plus `*:name`). */
  find(xpath: string): XmlNode[];
  first(xpath: string): XmlNode | undefined;
  attr(name: string): string | undefined;
}
declare const xml: {
  /** Throws when the text is not well-formed XML. */
  parse(text: string): XmlNode;
};

declare class URLSearchParams implements Iterable<[string, string]> {
  constructor(init?: string | Record<string, unknown> | Iterable<[string, unknown]>);
  readonly size: number;
  append(name: string, value: unknown): void;
  delete(name: string, value?: unknown): void;
  get(name: string): string | null;
  getAll(name: string): string[];
  has(name: string, value?: unknown): boolean;
  set(name: string, value: unknown): void;
  sort(): void;
  forEach(callback: (value: string, name: string, params: URLSearchParams) => void, thisArg?: unknown): void;
  entries(): IterableIterator<[string, string]>;
  keys(): IterableIterator<string>;
  values(): IterableIterator<string>;
  [Symbol.iterator](): IterableIterator<[string, string]>;
  toString(): string;
}

declare class URL {
  constructor(url: string, base?: string);
  static canParse(url: string, base?: string): boolean;
  static parse(url: string, base?: string): URL | null;
  href: string;
  protocol: string;
  username: string;
  password: string;
  host: string;
  hostname: string;
  port: string;
  pathname: string;
  search: string;
  hash: string;
  readonly origin: string;
  readonly searchParams: URLSearchParams;
  toString(): string;
  toJSON(): string;
}

declare class TextEncoder {
  readonly encoding: "utf-8";
  encode(input?: string): Uint8Array;
}

declare class TextDecoder {
  /** Any WHATWG encoding label: utf-8, latin1, windows-1252, shift_jis, ... */
  constructor(label?: string);
  readonly encoding: string;
  decode(input?: ArrayBuffer | ArrayBufferView): string;
}

/** A deep copy of plain data, Date, RegExp, Map, Set, ArrayBuffer and typed arrays. */
declare function structuredClone<T>(value: T): T;
