export const streamLabels = {
  sseConnect: "SSE Connect", sseReceive: "SSE Receive", sseClose: "SSE Close",
  wsConnect: "WebSocket Connect", wsSend: "WebSocket Send", wsReceive: "WebSocket Receive",
  wsClose: "WebSocket Close",
} as const;
export type StreamKind = keyof typeof streamLabels;
export const isStreamKind = (kind: string): kind is StreamKind => Object.hasOwn(streamLabels, kind);
