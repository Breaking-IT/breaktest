<script lang="ts">
  // A yes/no question in Studio's own style, in place of the system's dialog: see confirm.ts.
  import type { Confirmation, ConfirmRequest } from "./confirm";

  let { confirmation }: { confirmation: Confirmation } = $props();
  let request = $state<ConfirmRequest | null>(null);
  $effect(() => confirmation.subscribe((next) => (request = next)));
  const uid = `confirm-${Math.random().toString(36).slice(2, 10)}`;
  // Modal, so the rest of the window waits; the first button (cancel) has the focus.
  function open(dialog: HTMLDialogElement) { dialog.showModal(); }
</script>

{#if request}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
  <dialog class="confirm" use:open aria-labelledby="{uid}-title" aria-describedby={request.message || request.details?.length ? `${uid}-message` : undefined}
    oncancel={(event) => { event.preventDefault(); confirmation.answer(false); }}
    onclick={(event) => { if (event.target === event.currentTarget) confirmation.answer(false); }}>
    <h3 id="{uid}-title">{request.title}</h3>
    {#if request.message || request.details?.length}
      <div id="{uid}-message" class="body">
        {#each (request.message ?? "").split(/\n\s*\n/).filter(Boolean) as paragraph, i (i)}<p>{paragraph}</p>{/each}
        {#if request.details?.length}<ul>{#each request.details as line, i (i)}<li>{line}</li>{/each}</ul>{/if}
      </div>
    {/if}
    <div class="actions">
      <button onclick={() => confirmation.answer(false)}>{request.cancel ?? "Cancel"}</button>
      <button class="primary" class:danger={request.danger} onclick={() => confirmation.answer(true)}>{request.confirm ?? "OK"}</button>
    </div>
  </dialog>
{/if}

<style>
  .confirm {
    width: min(440px, 90vw);
    box-sizing: border-box;
    padding: 16px 18px 14px;
    background: var(--panel);
    color: var(--text);
    border: 1px solid var(--line);
    border-radius: 10px;
    box-shadow: 0 12px 32px rgb(0 0 0 / 0.35);
  }
  .confirm::backdrop { background: #0006; }
  h3 { margin: 0 0 6px; font-size: 14px; font-weight: 600; }
  .body { color: var(--dim); font-size: 12.5px; line-height: 1.45; overflow-wrap: anywhere; }
  p { margin: 0 0 8px; white-space: pre-line; }
  p:last-child { margin-bottom: 0; }
  ul { margin: 4px 0 0; padding-left: 18px; max-height: 40vh; overflow-y: auto; color: var(--text); }
  .actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
  .actions button { min-width: 72px; justify-content: center; }
  button.danger { background: var(--bad); border-color: var(--bad); color: var(--panel); }
</style>
