<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import Assistant from "./Assistant.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { appConfirmation } from "./confirm";
  import { applyTheme } from "./themes";
  import { chatLink, type ChatContext, type ChatTransfer } from "./chat-link";
  import type { ChatState } from "./agent-chat";

  let context = $state.raw<ChatContext>();
  let resume = $state.raw<ChatTransfer>();
  let panel = $state<Assistant>();
  let error = $state("");
  const channel = (window as Window & { __BT_CHAT__?: string }).__BT_CHAT__;
  const link = chatLink(channel!, async message => {
    if (message.type === "open" || message.type === "context") {
      if (message.type === "open") resume = message.transfer;
      context = message.context;
      applyTheme(context.theme);
      return;
    }
    if (!panel || !("path" in message) || message.path !== context?.path) return false;
    if (message.type === "ask") return panel.askAgent(message.prompt);
    if (message.type === "translate") await panel.translateImport(message.path, message.agent, message.prompt);
  });

  // Set when Studio did not take Chat back: closing the window again then discards what is unsent.
  let unreachable = false;
  let attaching = false;
  const closeWindow = () => invoke("chat_window_close").catch(e => { error = String(e); });

  /** Hands Chat back to Studio. The drafts stay here until Studio confirms it has them; Studio
   *  then closes this window. */
  async function attach() {
    if (attaching) return;
    if (!panel || !context) { await closeWindow(); return; }
    let transfer: ChatTransfer;
    try { transfer = panel.transfer(); }
    catch (e) { error = String(e); return; }
    attaching = true;
    error = "";
    try {
      await link.request({type:"attach", path:context.path, transfer});
      context = undefined;
    } catch (e) {
      unreachable = true;
      error = `Chat could not return to Studio: ${e instanceof Error ? e.message : String(e)} Close this window again to discard unsent messages.`;
    } finally { attaching = false; }
  }
  onMount(() => {
    const off = getCurrentWindow().onCloseRequested(event => {
      event.preventDefault();
      if (unreachable) void closeWindow();
      else void attach();
    });
    void off.then(() => link.send({type:"ready"}));
    return () => { link.close(); void off.then(remove => remove()); };
  });
</script>

{#if error}<p role="alert">{error}</p>{/if}
{#if context}
  <Assistant bind:this={panel} path={context.path} defaultAgent={context.defaultAgent} section={context.section}
    {resume} onClose={() => void attach()} onAttach={() => void attach()}
    sync={async () => { await link.request({type:"sync", path:context!.path}); }}
    undoTurn={async (chat,turn,files) => await link.request({type:"undo", path:context!.path, chat, turn, files}) as ChatState} />
{:else}
  <p>Moving chat…</p>
{/if}
<ConfirmDialog confirmation={appConfirmation} />
