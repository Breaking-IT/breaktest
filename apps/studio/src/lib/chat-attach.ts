import { derived, get, writable } from "svelte/store";
import type { ChatTransfer } from "./chat-link.ts";

// Only a failed handover with a visible discard warning permits closing without a transfer.
// A local snapshot error (e.g. a send in progress) never permits discarding the draft.
type State =
  | { phase: "editing" | "failed"; error: string }
  | { phase: "pending" | "attached"; error: "" };

export function chatAttachment(
  snapshot: () => ChatTransfer,
  handover: (transfer: ChatTransfer) => Promise<unknown>,
  closeWindow: () => Promise<unknown>,
) {
  const state = writable<State>({ phase: "editing", error: "" });

  async function attach() {
    const { phase } = get(state);
    if (phase === "pending" || phase === "attached") return;
    let transfer: ChatTransfer;
    try {
      transfer = snapshot();
    } catch (e) {
      state.set({ phase: "editing", error: String(e) });
      return;
    }
    state.set({ phase: "pending", error: "" });
    try {
      if (await handover(transfer) !== true) throw new Error("Studio did not confirm the transfer.");
      state.set({ phase: "attached", error: "" });
    } catch (e) {
      const reason = e instanceof Error ? e.message : String(e);
      state.set({ phase: "failed", error: `Chat could not return to Studio: ${reason} Close this window again to discard unsent messages.` });
    }
  }

  async function close(hasPanel: boolean) {
    const { phase } = get(state);
    if (phase === "pending") return;
    if (hasPanel && phase === "editing") return attach();
    try { await closeWindow(); }
    catch (e) { state.set({ phase: "editing", error: String(e) }); }
  }

  const view = derived(state, ({ phase, error }) => ({
    locked: phase === "pending" || phase === "attached",
    attached: phase === "attached",
    error,
  }));
  return { subscribe: view.subscribe, attach, close };
}
