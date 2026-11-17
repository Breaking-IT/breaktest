// The pieces of a request or response head the compare view needs: which headers change with
// every run, header lines as name and value, and the head of a sent request taken apart.

/** Headers whose value is expected to differ from one run to the next. */
const VOLATILE = new Set(["date", "age", "expires", "last-modified", "etag", "set-cookie", "cookie", "x-request-id", "x-correlation-id", "x-amzn-requestid", "x-amzn-trace-id", "cf-ray", "report-to", "nel", "server-timing", "content-length", "traceparent", "tracestate", "authorization", "if-none-match", "if-modified-since"]);
export const volatileName = (name: string): boolean => VOLATILE.has(name.toLowerCase());

/** A `Name: value` line as name and value; HTTP/2 pseudo headers (`:path: /`) keep their colon. */
export function splitHeader(line: string): { name: string; value: string } {
  const at = line.indexOf(":", line.startsWith(":") ? 1 : 0);
  return at < 0 ? { name: line.trim(), value: "" } : { name: line.slice(0, at).trim(), value: line.slice(at + 1).trim() };
}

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
