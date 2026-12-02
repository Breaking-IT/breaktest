// What a WebSocket or an event stream carried in a validation, kept per socket or stream for the
// request's "Messages" view. The engine's `webSocketFrame`, `webSocketClosed` and
// `serverSentEvent` events name the socket by `requestId` (a browser request's id, `p1:ws1`),
// the same id the handshake's sample has in `requestId`; the flow's id is part of the key as two
// flows of a run may share an id.

export type TrailMessage = {
  /** The browser's wall clock, on the clock of the samples' `startMs`. */
  at: number;
  direction?: "sent" | "received";
  /** A WebSocket message's opcode: 1 text, 2 binary. */
  opcode?: number;
  eventName?: string;
  eventId?: string;
  /** Text, or the base64 of a binary message, cut at TRAIL_DATA characters. */
  data: string;
  /** Bytes the engine counted. */
  size: number;
  /** The engine or this window cut `data`. */
  truncated?: boolean;
  /** A marker, not a message: the engine kept no more past its per-socket limit. */
  dropped?: boolean;
};
export type Trail = {
  kind: "websocket" | "sse";
  messages: TrailMessage[];
  /** The socket's close (`startMs`), when it closed. */
  closedAt: number | null;
  /** This window kept no more of it: its message budget was used up. */
  cut: boolean;
};

/** Messages kept per socket or stream (the engine itself stops at 2000, and says so). */
export const MAX_TRAIL_MESSAGES = 2100;
/** Characters of one message kept in the window; `size` still says how long it was. */
export const TRAIL_DATA = 16384;
/** Characters of all messages kept in the window; past it a message keeps a short start. */
export const MAX_TRAIL_CHARS = 16_000_000;
const SHORT = 512;

export const trailKey = (flowId: string | null | undefined, requestId: string): string => `${flowId ?? ""}\u0000${requestId}`;

type FrameEvent = { type: string; requestId: string; flowId?: string; startMs?: number; [field: string]: unknown };

/** The total of characters in the trails (for the budget); kept beside them by the reducer. */
export function addTrailEvent(trails: Record<string, Trail>, event: FrameEvent, used: { chars: number; messages: number }, maxMessages: number): void {
  const key = trailKey(event.flowId, event.requestId);
  const sse = event.type === "serverSentEvent";
  let trail = trails[key];
  if (!trail) trail = trails[key] = { kind: sse ? "sse" : "websocket", messages: [], closedAt: null, cut: false };
  const at = typeof event.startMs === "number" ? event.startMs : 0;
  if (event.type === "webSocketClosed") { trail.closedAt = at; return; }
  if (used.messages >= maxMessages || trail.messages.length >= MAX_TRAIL_MESSAGES) { trail.cut = true; return; }
  used.messages++;
  const message: TrailMessage = { at, data: "", size: 0 };
  if (event.direction === "sent" || event.direction === "received") message.direction = event.direction;
  if (event.dropped === true) message.dropped = true;
  else {
    let data = typeof event.data === "string" ? event.data : "";
    let truncated = event.truncated === true;
    const limit = used.chars >= MAX_TRAIL_CHARS ? SHORT : TRAIL_DATA;
    if (data.length > limit) { data = data.slice(0, limit); truncated = true; }
    used.chars += data.length;
    message.data = data;
    message.size = typeof event.size === "number" ? event.size : data.length;
    if (truncated) message.truncated = true;
    if (typeof event.opcode === "number") message.opcode = event.opcode;
    if (sse) { message.eventName = String(event.eventName ?? "message"); message.eventId = String(event.eventId ?? ""); }
  }
  trail.messages.push(message);
}

export const OPCODES: Record<number, string> = { 1: "Text", 2: "Binary", 8: "Close", 9: "Ping", 10: "Pong" };
export const messageType = (m: TrailMessage): string => (m.eventName != null ? "Event" : OPCODES[m.opcode ?? 1] ?? String(m.opcode));
export const isBinary = (m: TrailMessage): boolean => m.opcode === 2;

/** The bytes of a base64 text, or null when it is not one (a cut one is read as far as it goes). */
export function base64Bytes(text: string): Uint8Array | null {
  try {
    const whole = text.length - (text.length % 4);
    const raw = atob(text.slice(0, whole));
    return Uint8Array.from(raw, (c) => c.charCodeAt(0));
  } catch { return null; }
}

/** A binary message as hex, 16 bytes to a line with an offset; `limit` bytes at most. */
export function hexDump(base64: string, limit = 4096): string {
  const bytes = base64Bytes(base64);
  if (!bytes) return base64;
  const lines: string[] = [];
  const shown = Math.min(bytes.length, limit);
  for (let i = 0; i < shown; i += 16) {
    const row = Array.from(bytes.slice(i, Math.min(i + 16, shown)), (b) => b.toString(16).padStart(2, "0")).join(" ");
    lines.push(`${i.toString(16).padStart(4, "0")}  ${row}`);
  }
  return lines.join("\n") + (bytes.length > shown ? `\n… ${bytes.length - shown} more bytes` : "");
}

/** One line of what a message carries: the text on one line, or the first bytes in hex. */
export function previewText(m: TrailMessage, max = 120): string {
  if (m.dropped) return "";
  if (isBinary(m)) {
    const bytes = base64Bytes(m.data.slice(0, 64));
    const head = bytes ? Array.from(bytes.slice(0, 24), (b) => b.toString(16).padStart(2, "0")).join(" ") : m.data.slice(0, 48);
    return head + (m.size > 24 ? " …" : "");
  }
  const line = m.data.replace(/\s+/g, " ").trim();
  return line.length > max ? line.slice(0, max) + "…" : line;
}

/** The text pretty-printed when it is JSON, else as it is. */
export function prettyText(m: TrailMessage): { text: string; json: boolean } {
  if (isBinary(m)) return { text: hexDump(m.data), json: false };
  if (!m.truncated) {
    const t = m.data.trim();
    if ((t.startsWith("{") || t.startsWith("[")) ) {
      try { return { text: JSON.stringify(JSON.parse(t), null, 2), json: true }; } catch { /* not JSON */ }
    }
  }
  return { text: m.data, json: false };
}

/** Milliseconds from the socket's start, as the list shows them. */
export function offsetText(at: number, start: number): string {
  const d = at - start;
  if (!Number.isFinite(d)) return "—";
  return d < 1000 ? `${d.toFixed(d < 10 ? 1 : 0)} ms` : `${(d / 1000).toFixed(2)} s`;
}
