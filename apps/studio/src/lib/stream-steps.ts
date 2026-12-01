export const streamLabels = {
  sseConnect: "SSE Connect", sseReceive: "SSE Receive", sseClose: "SSE Close",
  wsConnect: "WebSocket Connect", wsSend: "WebSocket Send", wsReceive: "WebSocket Receive",
  wsClose: "WebSocket Close",
} as const;
export type StreamKind = keyof typeof streamLabels;
export const isStreamKind = (kind: string): kind is StreamKind => Object.hasOwn(streamLabels, kind);

export const matchLabels = {
  wsMatch: "WebSocket Match", udpMatch: "UDP Match", sseMatch: "SSE Match",
} as const;
export type MatchKind = keyof typeof matchLabels;
export const isMatchKind = (kind: string): kind is MatchKind => Object.hasOwn(matchLabels, kind);

export function matchKindFor(parent: string): MatchKind | undefined {
  switch (parent) {
    case "wsConnect": return "wsMatch";
    case "udpSend": return "udpMatch";
    case "sseConnect": return "sseMatch";
  }
}
