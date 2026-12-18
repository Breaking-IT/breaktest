<script lang="ts">
  import { onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import Assistant from "./Assistant.svelte";
  import { isDesktop } from "./backend";
  import { chatLink, type ChatContext, type ChatMessage, type ChatTransfer } from "./chat-link";
  import type { ChatState } from "./agent-chat";

  let { context, openEvidence, open, onClose, onAttach, sync, undoTurn, detached = $bindable(false) }: {
    context: ChatContext; openEvidence: import("./chat-ux").OpenEvidence; open: boolean; onClose: () => void; onAttach: () => void;
    sync: () => Promise<void>; undoTurn: (chat:string,id:string,files:string[]) => Promise<ChatState>;
    detached?: boolean;
  } = $props();

  let panel = $state<Assistant>();
  let resume = $state.raw<ChatTransfer>();
  let error = $state("");
  let link: ReturnType<typeof chatLink> | undefined;
  let channel = "";
  let stop: (() => void) | undefined;
  let timer: ReturnType<typeof setTimeout>;
  function reset() {
    clearTimeout(timer);
    link?.close();
    link = undefined;
    stop?.();
    stop = undefined;
    detached = false;
  }
  function close() {
    if (link) void invoke("chat_window_close");
    reset();
  }
  onDestroy(close);

  async function receive(message: ChatMessage) {
    if (message.type === "ready" && panel && !detached) {
      try {
        link!.send({type:"open", context, transfer:panel.transfer()});
        clearTimeout(timer);
        resume = undefined;
        detached = true;
      } catch (e) { error = String(e); close(); }
      return;
    }
    if (!detached || !("path" in message) || message.path !== context.path) throw new Error("Project changed.");
    switch (message.type) {
      case "evidence":
        await openEvidence(message.reference);
        await invoke("focus_main");
        return;
      case "sync": return sync();
      case "undo": return undoTurn(message.chat, message.turn, message.files);
      case "attach": {
        // The reply confirms the handover; the window waits for it before dropping its drafts.
        // Closing the link right away would swallow that reply, so the window closes just after.
        const current = link;
        resume = message.transfer;
        setTimeout(() => {
          if (current !== link) return;
          close();
          onAttach();
          void invoke("focus_main");
        });
        return true;
      }
    }
  }

  async function detach() {
    if (link) return;
    error = "";
    const name = channel = crypto.getRandomValues(new Uint32Array(4)).join("-");
    const current = link = chatLink(name, receive);
    try {
      // Only this opening's window counts: one of an earlier opening may still be closing.
      const off = await listen<string>("bt-chat-closed", ({payload}) => { if (payload === name && current === link) { reset(); onAttach(); } });
      if (current !== link) { off(); return; }
      stop = off;
      timer = setTimeout(() => { error = "Chat did not open. Try detaching again."; close(); }, 12000);
      await invoke("chat_window", {channel});
    } catch (e) { if (current === link) { error = String(e); close(); } }
  }
  $effect(() => {
    if (detached) link?.send({type:"context", context});
  });
  export function focus() {
    // A window that is gone is not opened again: it would wait for a handover that never comes.
    if (detached) void invoke("chat_window", {channel, create:false}).catch(e => { error = String(e); close(); onAttach(); });
  }
  export async function askAgent(prompt:string) {
    if (!detached) return panel?.askAgent(prompt) ?? false;
    focus();
    try { return await link?.request({type:"ask", path:context.path, prompt}) === true; }
    catch (e) { error = String(e); return false; }
  }
  export async function importDraft(path:string, prompt:string) {
    if (context.path !== path) return false;
    if (!detached) return panel?.importDraft(prompt) ?? false;
    focus();
    return await link?.request({type:"importDraft", path, prompt}) === true;
  }
  export async function translateImport(path:string, agent:string, prompt:string) {
    if (!detached) return panel?.translateImport(path, agent, prompt);
    focus();
    await link?.request({type:"translate", path, agent, prompt});
  }
</script>

{#if !detached}
  {#if error}<p role="alert">{error}</p>{/if}
  <Assistant bind:this={panel} path={context.path} defaultAgent={context.defaultAgent} section={context.section} contextFocus={context.focus} {openEvidence}
    {open} {resume} preview={!isDesktop} {sync} {onClose} {undoTurn} onDetach={isDesktop ? detach : undefined} />
{/if}
