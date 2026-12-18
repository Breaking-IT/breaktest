<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import Assistant from "./Assistant.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { appConfirmation } from "./confirm";
  import { applyTheme } from "./themes";
  import { chatAttachment } from "./chat-attach";
  import { chatLink, type ChatContext, type ChatTransfer } from "./chat-link";
  import type { ChatState } from "./agent-chat";

  let context = $state.raw<ChatContext>();
  let resume = $state.raw<ChatTransfer>();
  let panel = $state<Assistant>();
  const channel = (window as Window & { __BT_CHAT__?: string }).__BT_CHAT__;
  const link: ReturnType<typeof chatLink> = chatLink(channel!, async message => {
    if (message.type === "open" || message.type === "context") {
      if (message.type === "open") resume = message.transfer;
      context = message.context;
      applyTheme(context.theme);
      return;
    }
    if ($attachment.locked || !panel || !("path" in message) || message.path !== context?.path) return false;
    if (message.type === "importDraft") return panel.importDraft(message.prompt);
    if (message.type === "ask") return panel.askAgent(message.prompt);
    if (message.type === "translate") await panel.translateImport(message.path, message.agent, message.prompt);
  });

  const attachment = chatAttachment(
    () => panel!.transfer(),
    transfer => link.request({type:"attach", path:context!.path, transfer}),
    () => invoke("chat_window_close"),
  );
  const attach = () => void attachment.attach();

  onMount(() => {
    const off = getCurrentWindow().onCloseRequested(event => {
      event.preventDefault();
      void attachment.close(!!panel && !!context);
    });
    void off.then(() => link.send({type:"ready"}));
    return () => { link.close(); void off.then(remove => remove()); };
  });
</script>

{#if $attachment.error}<p role="alert">{$attachment.error}</p>{/if}
{#if context && !$attachment.attached}
  <Assistant bind:this={panel} path={context.path} defaultAgent={context.defaultAgent} section={context.section} contextFocus={context.focus}
    openEvidence={async reference => { await link.request({type:"evidence", path:context!.path, reference}); }}
    {resume} locked={$attachment.locked} onClose={attach} onAttach={attach}
    sync={async () => { await link.request({type:"sync", path:context!.path}); }}
    undoTurn={async (chat,turn,files) => await link.request({type:"undo", path:context!.path, chat, turn, files}) as ChatState} />
{/if}
{#if !context || $attachment.locked}<div class="moving" role="status">Moving chat…</div>{/if}
<ConfirmDialog confirmation={appConfirmation} />

<style>
  .moving {
    position: fixed; inset: 0; display: grid; place-items: center;
    background: color-mix(in srgb, var(--panel) 90%, transparent);
  }
</style>
