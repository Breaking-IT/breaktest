// The recorded request or response against the one a validation run sent or got, each as ONE
// text document: the request or status line, the headers one per line, an empty line, the body.
// The two documents are laid out alike (header names in lower case and sorted, bodies of the
// same type laid out the same way), so what a line diff finds is a real difference.

import { parseSentHead, recordedAuthority, splitHeader, withHost } from "./header-diff.ts";
import { diffLines, headerValue, normalHeaders, prettyBody, splitHead, volatileHeader, type DiffLine, type Recorded, type RecordedBody } from "./recorded.ts";
import type { ResponseImage } from "./response-view.ts";

export type Side = "request" | "response";

/** What a validation run reports of a request: the `sample` event. */
export type RunMessage = {
  method?: string | null;
  url: string | null;
  requestHeaders: string | null;
  requestBody?: string | null;
  requestBodySize?: number | null;
  requestBodyTruncated?: boolean | null;
  requestBodyBase64?: string | null;
  status: number;
  responseHeaders: string | null;
  responseBody: string | null;
  responseBodyTruncated?: boolean | null;
  responseImage?: ResponseImage | null;
  responseStats?: { decodedBytes: number | null } | null;
};

/** The line shown for a body the run did not keep, on both sides: there is nothing to compare. */
export const NOT_CAPTURED = "(body not captured)";

/** Older validation events kept the first 64 KiB and omitted the truncation flag. */
const RUN_BODY_LIMIT = 64 * 1024;
/** Bodies longer than this are compared as they are, without laying them out first. */
const PRETTY_LIMIT = 1024 * 1024;

const kb = (bytes: number): string => bytes < 1024 ? `${bytes} B` : bytes < 1024 * 1024 ? `${(bytes / 1024).toFixed(1)} KiB` : `${(bytes / 1024 / 1024).toFixed(1)} MiB`;
const looksBinary = (text: string): boolean => text.includes("\u0000") || (text.match(/�/g)?.length ?? 0) > Math.max(8, text.length / 100);
const binaryType = (type: string): boolean => /^(image|audio|video|font)\/|octet-stream|zip|gzip|pdf|protobuf|wasm/.test(type.toLowerCase()) && !/svg/.test(type);
const bare = (type: string): string => type.split(";")[0].trim().toLowerCase();

/** A body as a run sent or received it: its text (the start of a long one), its full size when
 * known (null: unknown), and whether it is binary (then only its size is known). */
type RunBody = { text: string | null; size: number | null; type: string; binary?: boolean; truncated?: boolean };
const truncated = (flag: boolean | null | undefined, size: number | null | undefined) => flag ?? ((size ?? 0) > RUN_BODY_LIMIT);

/** The boundary of a multipart body: from the first of `types` (a MIME type, a Content-Type
 * header) that names it; for a multipart type that does not, from the body's first delimiter
 * line. Null when the body is not multipart. */
function multipartBoundary(text: string, ...types: (string | null | undefined)[]): string | null {
  if (!types.some((type) => type && /multipart\//i.test(type))) return null;
  for (const type of types) {
    const named = type ? /;\s*boundary=(?:"([^"]+)"|([^";\s]+))/i.exec(type) : null;
    if (named) return named[1] ?? named[2];
  }
  return /^--([^\r\n]{1,200}?)\r?\n/.exec(text)?.[1] ?? null;
}

/** Multipart bodies carry a boundary made up anew for every message: the same parts with
 * another boundary are the same body. */
function sameBoundary(text: string, ...types: (string | null | undefined)[]): string {
  const boundary = multipartBoundary(text, ...types);
  return boundary ? text.split(boundary).join("BOUNDARY") : text;
}

/** The recorded body and the run's as the text of each side's document. */
function bodyTexts(recorded: RecordedBody | null, recordedType: string, run: RunBody): [string, string] {
  const type = recorded?.mimeType || recordedType;
  const runText = run.text ?? "";
  const noText = !runText && !run.binary;
  // Not kept: neither side shows its body (the one that is there would only read as removed).
  if (recorded?.omitted || (noText && (run.size == null ? !!recorded && recorded.size > 0 : run.size > 0))) return [NOT_CAPTURED, NOT_CAPTURED];
  if (recorded?.binary || run.binary || binaryType(type) || binaryType(run.type) || looksBinary(runText)) {
    const size = run.size ?? (runText ? new TextEncoder().encode(runText).length : null);
    const side = (bytes: number | null, kind: string) => `(binary body${bytes != null ? `, ${kb(bytes)}` : ""}${kind ? `, ${bare(kind)}` : ""})`;
    return [recorded ? side(recorded.size, type) : "", noText && !size ? "" : side(size, run.type)];
  }
  let left = sameBoundary(recorded?.text ?? "", recorded?.mimeType, recordedType), right = sameBoundary(runText, run.type);
  let pretty = !recorded?.truncated;
  // The run keeps the start of a long body: compare that much of both, as they are.
  if (run.truncated ?? ((run.size ?? new TextEncoder().encode(right).length) >= RUN_BODY_LIMIT)) {
    pretty = false;
    if (left.length > right.length) left = left.slice(0, right.length);
  }
  if (left.length > PRETTY_LIMIT || right.length > PRETTY_LIMIT) pretty = false;
  if (pretty) {
    const a = prettyBody(left, type), b = prettyBody(right, run.type || type);
    // Only when both read as the same type: otherwise the layout itself would be the difference.
    if (a.format === b.format) { left = a.text; right = b.text; }
  }
  return [left, right];
}

/** `/path?query` of a URL, the query parameters in name order; the origin is left out, as
 * another base URL changes it. */
function target(url: string): string {
  const at = url.indexOf("?");
  let path = at < 0 ? url : url.slice(0, at);
  const origin = /^[a-z][a-z0-9+.-]*:\/\/[^/?#]*/i.exec(path);
  if (origin) path = path.slice(origin[0].length) || "/";
  if (at < 0) return path;
  const query = url.slice(at + 1).split("#")[0].split("&").filter(Boolean).map((part, index) => ({ part, index, name: part.split("=")[0] }));
  query.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : a.index - b.index));
  return query.length ? `${path}?${query.map((q) => q.part).join("&")}` : path;
}

/** The size in bytes of a base64 text (no padding counted). */
const base64Bytes = (text: string) => { const clean = text.replace(/\s+/g, ""); return Math.floor((clean.length * 3) / 4) - (clean.endsWith("==") ? 2 : clean.endsWith("=") ? 1 : 0); };

const toLines = (head: string, headers: string[], body: string): string[] => [head, ...headers, "", ...(body ? body.replace(/\r\n/g, "\n").split("\n") : [])];

export type Compared = {
  /** The recorded document, then the run's, line by line. */
  left: string[];
  right: string[];
  lines: DiffLine[];
  /** Header lines whose value is expected to change from one run to the next: shown dimmed. */
  volatile: Set<string>;
};

/** The recorded request or response and the run's, as two documents and their line diff. */
export function compareDocuments(recorded: Recorded, run: RunMessage, side: Side): Compared {
  let heads: [string, string], headers: [string[], string[]], bodies: [string, string];
  if (side === "request") {
    const sent = parseSentHead(run.requestHeaders);
    const method = (run.method ?? sent.method ?? "").toUpperCase();
    heads = [`${recorded.request.method.toUpperCase()} ${target(recorded.request.url)}`, `${method || "?"} ${target(run.url || sent.target || "")}`];
    // A head of HTTP/2 names the host in `:authority`; a recording of HTTP/1.1 in `Host`.
    headers = [normalHeaders(withHost(recorded.request.headers, recordedAuthority(recorded.request.headers))), normalHeaders(withHost(sent.headers, sent.authority))];
    const binary = !!run.requestBodyBase64 && run.requestBody == null;
    const size = run.requestBodySize ?? (binary ? base64Bytes(run.requestBodyBase64!) : run.requestBody != null ? new TextEncoder().encode(run.requestBody).length : 0);
    bodies = bodyTexts(recorded.request.body, headerValue(recorded.request.headers, "content-type"), { text: binary ? null : run.requestBody ?? null, size, type: headerValue(sent.headers, "content-type"), binary, truncated: run.requestBodyTruncated ?? undefined });
  } else {
    const head = splitHead(run.responseHeaders);
    heads = [`HTTP ${recorded.response.status}`, run.status ? `HTTP ${run.status}` : "no response"];
    headers = [normalHeaders(recorded.response.headers), normalHeaders(head.headers)];
    bodies = bodyTexts(recorded.response.body, headerValue(recorded.response.headers, "content-type"), { text: run.responseBody, size: run.responseImage?.size ?? run.responseStats?.decodedBytes ?? null, type: run.responseImage?.mimeType ?? headerValue(head.headers, "content-type"), binary: !!run.responseImage, truncated: run.responseBodyTruncated ?? undefined });
  }
  const left = toLines(heads[0], headers[0], bodies[0]), right = toLines(heads[1], headers[1], bodies[1]);
  // A changed date or cookie is expected; so is another Host with another base URL.
  const volatile = new Set([...headers[0], ...headers[1]].filter((line) => volatileHeader(line) || (side === "request" && splitHeader(line).name === "host")));
  return { left, right, lines: diffLines(left, right), volatile };
}

/** Percentage of nonblank response lines changed, relative to the longer normalized document. */
export function responseDiffPercent(recorded: Recorded, run: RunMessage): number | null {
  const body = recorded.response.body;
  if (!run.status || !recorded.response.status || run.responseImage || body?.omitted || body?.truncated || body?.binary) return null;
  const live = run.responseBody ?? "";
  const size = run.responseStats?.decodedBytes;
  if ((!live && (size ?? body?.size ?? 0) > 0) || truncated(run.responseBodyTruncated, size)
      || looksBinary(live) || binaryType(body?.mimeType ?? headerValue(recorded.response.headers, "content-type"))
      || binaryType(headerValue(splitHead(run.responseHeaders).headers, "content-type"))) return null;
  const { lines } = compareDocuments(recorded, run, "response");
  let same = 0, removed = 0, added = 0;
  for (const line of lines) {
    if (!line.text.trim()) continue;
    if (line.op === "same") same++;
    else if (line.op === "removed") removed++;
    else added++;
  }
  const changed = Math.max(removed, added);
  return 100 * changed / Math.max(1, same + changed);
}

/** "Response · recorded 23 Sep 10:21 ↔ this run" */
export function compareTitle(side: Side, startedAt?: string): string {
  const when = startedAt ? new Date(startedAt) : null;
  const two = (n: number) => String(n).padStart(2, "0");
  const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  const at = when && !Number.isNaN(when.getTime()) ? ` ${when.getDate()} ${MONTHS[when.getMonth()]} ${two(when.getHours())}:${two(when.getMinutes())}` : "";
  return `${side === "request" ? "Request" : "Response"} · recorded${at} ↔ this run`;
}
