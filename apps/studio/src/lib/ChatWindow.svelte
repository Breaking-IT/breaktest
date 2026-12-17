<script lang="ts">
  import { onMount } from "svelte";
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

  function attach() {
    if (!panel || !context) return;
    try {
      link.send({type:"attach", path:context.path, transfer:panel.transfer()});
      context = undefined;
    } catch (e) { error = String(e); }
  }
  onMount(() => {
    const off = getCurrentWindow().onCloseRequested(event => {
      event.preventDefault();
      attach();
    });
    void off.then(() => link.send({type:"ready"}));
    return () => { link.close(); void off.then(remove => remove()); };
  });
</script>

{#if error}<p role="alert">{error}</p>{/if}
{#if context}
  <Assistant bind:this={panel} path={context.path} defaultAgent={context.defaultAgent} section={context.section}
    {resume} onClose={attach} onAttach={attach}
    sync={async () => { await link.request({type:"sync", path:context!.path}); }}
    undoTurn={async (chat,turn,files) => await link.request({type:"undo", path:context!.path, chat, turn, files}) as ChatState} />
{:else}
  <p>Moving chat…</p>
{/if}
<ConfirmDialog confirmation={appConfirmation} />
