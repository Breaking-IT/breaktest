// Two sets of HTTP headers lined up by name: what was recorded against what a run sent or got.
// Names are compared in any case, the order of headers is not a difference (it is told apart as
// a hint), and a name that repeats is compared by its values, in any order.

/** Headers whose value is expected to differ from one run to the next. */
const VOLATILE = new Set(["date", "age", "expires", "last-modified", "etag", "set-cookie", "cookie", "x-request-id", "x-correlation-id", "x-amzn-requestid", "x-amzn-trace-id", "cf-ray", "report-to", "nel", "server-timing", "content-length", "traceparent", "tracestate", "authorization", "if-none-match", "if-modified-since"]);
export const volatileName = (name: string): boolean => VOLATILE.has(name.toLowerCase());

export type HeaderState = "same" | "changed" | "added" | "removed";
/** One header name: its values on either side, in the order they came. */
export type HeaderRow = { name: string; key: string; recorded: string[]; run: string[]; state: HeaderState; volatile: boolean; reordered: boolean };
export type HeaderDiff = {
  rows: HeaderRow[];
  /** The names both sides have come in another order: not a difference, only a hint. */
  orderDiffers: boolean;
  /** Rows that differ and are not expected to. */
  counted: number;
};

/** A `Name: value` line as name and value; HTTP/2 pseudo headers (`:path: /`) keep their colon. */
export function splitHeader(line: string): { name: string; value: string } {
  const at = line.indexOf(":", line.startsWith(":") ? 1 : 0);
  return at < 0 ? { name: line.trim(), value: "" } : { name: line.slice(0, at).trim(), value: line.slice(at + 1).trim() };
}

type Entry = { name: string; key: string; values: string[] };
function group(pairs: [string, string][], exact: boolean): Entry[] {
  const out = new Map<string, Entry>();
  for (const [name, value] of pairs) {
    const key = exact ? name : name.toLowerCase();
    const entry = out.get(key) ?? { name, key, values: [] };
    entry.values.push(value);
    out.set(key, entry);
  }
  return [...out.values()];
}

/** Header lines as name and value pairs, without pseudo headers and empty lines. */
export function headerPairs(lines: string[]): [string, string][] {
  return lines.filter((line) => line.trim()).map((line) => splitHeader(line)).filter(({ name }) => name && !name.startsWith(":")).map(({ name, value }) => [name, value]);
}

/** Headers whose value is a comma-separated list (RFC 9110 `#element`): `accept: a, b` is the
 * same as two `accept` lines. Not headers where a comma is part of the data (dates, cookies,
 * `User-Agent`, entity tags, links). */
const LISTS = new Set(["accept", "accept-charset", "accept-encoding", "accept-language", "accept-ranges", "access-control-allow-headers", "access-control-allow-methods", "access-control-expose-headers", "access-control-request-headers", "allow", "cache-control", "connection", "content-encoding", "content-language", "keep-alive", "pragma", "prefer", "te", "trailer", "transfer-encoding", "upgrade", "vary", "via", "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "sec-ch-ua", "sec-ch-ua-full-version-list"]);
export const listHeader = (name: string): boolean => LISTS.has(name.toLowerCase());

/** The members of a list header's value: split at commas outside quotes, trimmed, empty ones
 * left out. */
export function listMembers(value: string): string[] {
  const out: string[] = [];
  let quoted = false, member = "";
  for (let i = 0; i < value.length; i++) {
    const c = value[i];
    if (quoted && c === "\\") { member += c + (value[i + 1] ?? ""); i++; continue; }
    if (c === '"') quoted = !quoted;
    if (c === "," && !quoted) { out.push(member); member = ""; continue; }
    member += c;
  }
  out.push(member);
  return out.map((m) => m.trim()).filter(Boolean);
}

const sorted = (values: string[]) => [...values].sort();
const sameList = (a: string[], b: string[]) => a.length === b.length && a.every((value, i) => value === b[i]);

/** Named values lined up by name (`exact`: names in their own case, as query parameters are).
 * Rows follow the left side's order; names only the right side has come after them, in its
 * order. */
export function diffPairs(recorded: [string, string][], run: [string, string][], exact = false): HeaderDiff {
  const left = group(recorded, exact), right = group(run, exact);
  const rightByKey = new Map(right.map((entry) => [entry.key, entry]));
  const leftKeys = new Set(left.map((entry) => entry.key));
  const volatile = (key: string) => !exact && volatileName(key);
  const rows: HeaderRow[] = [];
  for (const entry of left) {
    const other = rightByKey.get(entry.key);
    if (!other) { rows.push({ name: entry.name, key: entry.key, recorded: entry.values, run: [], state: "removed", volatile: volatile(entry.key), reordered: false }); continue; }
    // A list header is compared by its members, however they are spread over lines.
    const members = (values: string[]) => !exact && listHeader(entry.key) ? values.flatMap(listMembers) : values;
    const mine = members(entry.values), theirs = members(other.values);
    const same = sameList(sorted(mine), sorted(theirs));
    rows.push({ name: entry.name, key: entry.key, recorded: entry.values, run: other.values, state: same ? "same" : "changed", volatile: volatile(entry.key), reordered: same && !sameList(mine, theirs) });
  }
  for (const entry of right) if (!leftKeys.has(entry.key)) rows.push({ name: entry.name, key: entry.key, recorded: [], run: entry.values, state: "added", volatile: volatile(entry.key), reordered: false });
  const common = (entries: Entry[]) => entries.filter((entry) => leftKeys.has(entry.key) && rightByKey.has(entry.key)).map((entry) => entry.key);
  return { rows, orderDiffers: !sameList(common(left), common(right)), counted: rows.filter((row) => row.state !== "same" && !row.volatile).length };
}

/** The recorded header lines against the run's, by name in any case; pseudo headers are left
 * out. */
export const diffHeaders = (recorded: string[], run: string[]): HeaderDiff => diffPairs(headerPairs(recorded), headerPairs(run));

/** What the run's head says about the request line: HTTP/1.1 sends `GET /path HTTP/1.1` first,
 * HTTP/2 and HTTP/3 send pseudo headers (`:method: GET`, `:path: /`) first. */
export type SentHead = { method: string | null; target: string | null; version: string | null; authority: string | null; scheme: string | null; pseudo: [string, string][]; headers: string[] };

export function parseSentHead(raw: string | null | undefined): SentHead {
  const lines = (raw ?? "").split(/\r?\n/).map((line) => line.trimEnd()).filter(Boolean);
  const out: SentHead = { method: null, target: null, version: null, authority: null, scheme: null, pseudo: [], headers: [] };
  const first = lines[0] ?? "";
  const requestLine = /^([A-Za-z-]+) (\S+)(?: (HTTP\/[\d.]+))?$/.exec(first);
  if (requestLine && !first.startsWith(":") && !/^[^\s:]+:\s/.test(first)) {
    [, out.method, out.target] = requestLine;
    out.version = requestLine[3] ?? null;
    lines.shift();
  }
  for (const line of lines) {
    if (line.startsWith(":")) {
      const { name, value } = splitHeader(line);
      out.pseudo.push([name, value]);
      if (name === ":method") out.method ??= value;
      else if (name === ":path") out.target ??= value;
      else if (name === ":authority") out.authority = value;
      else if (name === ":scheme") out.scheme = value;
    } else out.headers.push(line);
  }
  return out;
}

/** Headers with `Host` for an HTTP/2 or HTTP/3 head that names the host in `:authority`, so a
 * recording made over another protocol lines up with it. */
export function withHost(headers: string[], authority: string | null): string[] {
  if (!authority || headers.some((line) => splitHeader(line).name.toLowerCase() === "host")) return headers;
  return [`host: ${authority}`, ...headers];
}

/** The `:authority` pseudo header of a recorded header list (HAR files of HTTP/2 keep them). */
export function recordedAuthority(headers: string[]): string | null {
  for (const line of headers) if (line.startsWith(":")) { const { name, value } = splitHeader(line); if (name === ":authority") return value; }
  return null;
}
