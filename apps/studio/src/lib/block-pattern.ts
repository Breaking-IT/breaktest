/** The `browser.block` pattern for a request: its own module, so the validation window gets it
 *  without the TypeScript compiler the source edit needs (`browser-block.ts`). */
export type BlockScope = "domain" | "path";

/** The host pattern (`cdn.example.com`, with a port the URL names) or the URL glob of its path,
 *  matching any query (`cdn.example.com/collect?**`). A host pattern matches any scheme, so a
 *  WebSocket gets one; a glob starting with a host matches only HTTP(S). Null otherwise. */
export function blockPattern(url: string, scope: BlockScope): string | null {
  let parsed: URL;
  try { parsed = new URL(url); } catch { return null; }
  const http = parsed.protocol === "http:" || parsed.protocol === "https:";
  if (!parsed.host || !(http || (scope === "domain" && (parsed.protocol === "ws:" || parsed.protocol === "wss:")))) return null;
  if (scope === "domain") return parsed.host;
  // The query is left out of the pattern: it often carries ids that change per request, and may
  // hold characters a pattern cannot (`{`, `"`, …). A glob starting with a host matches either scheme.
  return parsed.host + parsed.pathname + (parsed.search ? "?**" : "");
}
