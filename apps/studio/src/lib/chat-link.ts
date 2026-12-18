import type { ChatState } from "./agent-chat";
import type { ModelChoice } from "./chat-model";
import type { QueuedMessage } from "./chat-queue";
import type { ChatIndex } from "./chat-tabs";
import type { Section } from "./chat-view";
import type { Theme } from "./themes";

// Only transient UI state travels. The backend owns the conversations and running agents.
// Structured cloning keeps pasted images as Files without writing drafts to disk.
export type TabDraft = {
  draft: string; screenshot: File | null; choice: ModelChoice; queue: QueuedMessage[];
  queueId: number; held: boolean; editing: string; editText: string; error: string;
};
export type ChatTransfer = { index: ChatIndex; unread: Record<string, boolean>; tabs: Record<string, TabDraft> };
export type ChatContext = { focus: import("./chat-ux").ChatFocus; path: string; section: Section; theme: Theme; defaultAgent: string };

export type ChatMessage =
  | { type: "ready" }
  | { type: "open"; context: ChatContext; transfer: ChatTransfer }
  | { type: "context"; context: ChatContext }
  | { type: "attach"; path: string; transfer: ChatTransfer }
  | { type: "evidence"; path: string; reference: string }
  | { type: "sync"; path: string }
  | { type: "undo"; path: string; chat: string; turn: string; files: string[] }
  | { type: "ask"; path: string; prompt: string }
  | { type: "importDraft"; path: string; prompt: string }
  | { type: "translate"; path: string; agent: string; prompt: string };

type Answer = ChatState | boolean | void;
type Packet = { id: number; message: ChatMessage } | { reply: number; value?: Answer; error?: string };

// Each opening has its own random channel, even with multiple Studio instances on the same origin.
export function chatLink(name: string, receive: (message: ChatMessage) => Answer | Promise<Answer>) {
  const channel = new BroadcastChannel(name);
  let sequence = 0;
  let closed = false;
  const waiting = new Map<number, (packet: Extract<Packet, { reply: number }>) => void>();
  channel.onmessage = async ({ data }: MessageEvent<Packet>) => {
    if ("reply" in data) { waiting.get(data.reply)?.(data); return; }
    try {
      const value = await receive(data.message);
      if (!closed && data.id) channel.postMessage({ reply: data.id, value });
    } catch (error) {
      if (!closed && data.id) channel.postMessage({ reply: data.id, error: String(error) });
    }
  };
  return {
    send(message: ChatMessage) { channel.postMessage({ id: 0, message }); },
    request(message: ChatMessage) {
      const id = ++sequence;
      return new Promise<Answer>((resolve, reject) => {
        const timeout = setTimeout(() => {
          waiting.delete(id);
          reject(new Error("Chat window did not respond."));
        }, 60000);
        waiting.set(id, packet => {
          clearTimeout(timeout);
          waiting.delete(id);
          if (packet.error) reject(new Error(packet.error));
          else resolve(packet.value);
        });
        try { channel.postMessage({ id, message }); }
        catch (error) { waiting.get(id)?.({ reply: id, error: String(error) }); }
      });
    },
    close() {
      closed = true;
      channel.close();
      for (const [reply, done] of waiting) done({ reply, error: "Chat window closed." });
    },
  };
}
