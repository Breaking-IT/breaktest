<script lang="ts">
  import { onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import Assistant from "./Assistant.svelte";
  import { isDesktop } from "./backend";
  import { chatLink, type ChatContext, type ChatMessage, type ChatTransfer } from "./chat-link";
  import type { ChatState } from "./agent-chat";

  let { context, open, onClose, onAttach, sync, undoTurn, detached = $bindable(false) }: {
    context: ChatContext; open: boolean; onClose: () => void; onAttach: () => void;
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
      case "sync": return sync();
      case "undo": return undoTurn(message.chat, message.turn, message.files);
      case "attach":
        resume = message.transfer;
        close();
        onAttach();
        void invoke("focus_main");
    }
  }

  async function detach() {
    if (link) return;
    error = "";
    channel = crypto.getRandomValues(new Uint32Array(4)).join("-");
    const current = link = chatLink(channel, receive);
    try {
      const off = await listen("bt-chat-closed", () => { if (current === link) { reset(); onAttach(); } });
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
    if (detached) void invoke("chat_window", {channel}).catch(e => { error = String(e); close(); onAttach(); });
  }
  export async function askAgent(prompt:string) {
    if (!detached) return panel?.askAgent(prompt) ?? false;
    focus();
    try { return await link?.request({type:"ask", path:context.path, prompt}) === true; }
    catch (e) { error = String(e); return false; }
  }
  export async function translateImport(path:string, agent:string, prompt:string) {
    if (!detached) return panel?.translateImport(path, agent, prompt);
    focus();
    await link?.request({type:"translate", path, agent, prompt});
  }
</script>

{#if !detached}
  {#if error}<p role="alert">{error}</p>{/if}
  <Assistant bind:this={panel} path={context.path} defaultAgent={context.defaultAgent} section={context.section}
    {open} {resume} preview={!isDesktop} {sync} {onClose} {undoTurn} onDetach={isDesktop ? detach : undefined} />
{/if}
