// The request a validation run sent against the request that was recorded: request line,
// headers and body, lined up so that only real differences show.

import { diffHeaders, diffPairs, parseSentHead, recordedAuthority, withHost, type HeaderDiff } from "./header-diff.ts";
import { compareBodies, headerValue, type BodyDiff, type Recorded } from "./recorded.ts";

/** What a validation run reports of the request it sent (the `sample` event). */
export type SentRequest = {
  method?: string | null;
  url: string | null;
  requestHeaders: string | null;
  requestBody?: string | null;
  requestBodySize?: number | null;
  requestBodyTruncated?: boolean | null;
  requestBodyBase64?: string | null;
};

export type Part = { recorded: string; run: string; same: boolean };
export type RequestLineDiff = {
  method: Part;
  /** Scheme, host and port: another profile's base URL is expected to change it, so it is shown
   * but not counted. */
  origin: Part;
  path: Part;
  query: HeaderDiff;
  /** The method, path and query parameters are as recorded. */
  same: boolean;
};
export type RequestDiff = { line: RequestLineDiff; headers: HeaderDiff; body: BodyDiff; differences: number };

/** A URL in parts; a URL that does not parse is all path. */
function urlParts(url: string): { origin: string; path: string; query: [string, string][] } {
  try {
    const parsed = new URL(url);
    return { origin: parsed.origin === "null" ? `${parsed.protocol}//${parsed.host}` : parsed.origin, path: parsed.pathname, query: [...parsed.searchParams] };
  } catch {
    const at = url.indexOf("?");
    return { origin: "", path: at < 0 ? url : url.slice(0, at), query: at < 0 ? [] : [...new URLSearchParams(url.slice(at + 1))] };
  }
}

/** The run's URL: the sample's own, else built from the head (request target or `:path`). */
function runUrl(sent: SentRequest, head: ReturnType<typeof parseSentHead>): string {
  if (sent.url) return sent.url;
  if (!head.target) return "";
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(head.target)) return head.target;
  const host = head.authority ?? head.headers.map((line) => /^host:\s*(.*)$/i.exec(line)?.[1]).find(Boolean);
  return host ? `${head.scheme ?? "http"}://${host}${head.target}` : head.target;
}

/** The size in bytes of a base64 text (no padding counted). */
const base64Bytes = (text: string) => { const clean = text.replace(/\s+/g, ""); return Math.floor((clean.length * 3) / 4) - (clean.endsWith("==") ? 2 : clean.endsWith("=") ? 1 : 0); };

export function diffRequest(recorded: Recorded, sent: SentRequest): RequestDiff {
  const head = parseSentHead(sent.requestHeaders);
  const recordedMethod = recorded.request.method.toUpperCase();
  const method = (sent.method ?? head.method ?? "").toUpperCase();
  const was = urlParts(recorded.request.url), now = urlParts(runUrl(sent, head));
  const query = diffPairs(was.query, now.query, true);
  const line: RequestLineDiff = {
    method: { recorded: recordedMethod, run: method || "?", same: recordedMethod === method },
    origin: { recorded: was.origin, run: now.origin, same: was.origin === now.origin },
    path: { recorded: was.path, run: now.path, same: was.path === now.path },
    query,
    same: false,
  };
  line.same = line.method.same && line.path.same && query.rows.every((row) => row.state === "same");

  // A head of HTTP/2 names the host in `:authority`; a recording of HTTP/1.1 in `Host`.
  const recordedHeaders = withHost(recorded.request.headers, recordedAuthority(recorded.request.headers));
  const headers = diffHeaders(recordedHeaders, withHost(head.headers, head.authority));
  // Another host is expected with another base URL: Host follows it, as the origin does.
  if (!line.origin.same) {
    for (const row of headers.rows) if (row.key === "host") row.volatile = true;
    headers.counted = headers.rows.filter((row) => row.state !== "same" && !row.volatile).length;
  }

  const type = headerValue(head.headers, "content-type");
  const binary = !!sent.requestBodyBase64 && sent.requestBody == null;
  const size = sent.requestBodySize ?? (binary ? base64Bytes(sent.requestBodyBase64!) : sent.requestBody != null ? new TextEncoder().encode(sent.requestBody).length : null);
  const body = compareBodies(recorded.request.body, headerValue(recorded.request.headers, "content-type"), { text: binary ? null : sent.requestBody ?? null, size, type, binary, truncated: !!sent.requestBodyTruncated }, "request body");

  const differences = (line.method.same ? 0 : 1) + (line.path.same ? 0 : 1) + query.counted + headers.counted + (body.same === false ? Math.max(1, body.lines ? body.lines.filter((l) => l.op !== "same").length : 1) : 0);
  return { line, headers, body, differences };
}
