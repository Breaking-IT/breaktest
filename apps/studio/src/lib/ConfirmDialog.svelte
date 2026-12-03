<script lang="ts" module>
  // A yes/no question asked inside Studio, in its own style, in place of the system's dialog.
  // A screen keeps one `Confirmation`, renders `<ConfirmDialog {confirmation} />` once, and
  // awaits `confirmation.ask({ … })`: true when the person confirms, false when they cancel,
  // press Escape or click outside.
  export type ConfirmRequest = {
    title: string;
    /** What confirming does, below the title. */
    message?: string;
    /** The confirming button's label; "OK" when not given. */
    confirm?: string;
    cancel?: string;
    /** The confirming button in the colour of a destructive action. */
    danger?: boolean;
  };

  export class Confirmation {
    request = $state<ConfirmRequest | null>(null);
    #resolve: ((ok: boolean) => void) | null = null;

    /** Shows the question; a question still open is answered no. */
    ask(request: ConfirmRequest): Promise<boolean> {
      this.#resolve?.(false);
      this.request = request;
      return new Promise((resolve) => (this.#resolve = resolve));
    }

    answer(ok: boolean) {
      const resolve = this.#resolve;
      this.#resolve = null;
      this.request = null;
      resolve?.(ok);
    }
  }
</script>

<script lang="ts">
  let { confirmation }: { confirmation: Confirmation } = $props();
  const uid = `confirm-${Math.random().toString(36).slice(2, 10)}`;
  // Modal, so the rest of the window waits; the first button (cancel) has the focus.
  function open(dialog: HTMLDialogElement) { dialog.showModal(); }
</script>

{#if confirmation.request}
  {@const request = confirmation.request}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
  <dialog class="confirm" use:open aria-labelledby="{uid}-title" aria-describedby={request.message ? `${uid}-message` : undefined}
    oncancel={(event) => { event.preventDefault(); confirmation.answer(false); }}
    onclick={(event) => { if (event.target === event.currentTarget) confirmation.answer(false); }}>
    <h3 id="{uid}-title">{request.title}</h3>
    {#if request.message}<p id="{uid}-message">{request.message}</p>{/if}
    <div class="actions">
      <button onclick={() => confirmation.answer(false)}>{request.cancel ?? "Cancel"}</button>
      <button class="primary" class:danger={request.danger} onclick={() => confirmation.answer(true)}>{request.confirm ?? "OK"}</button>
    </div>
  </dialog>
{/if}

<style>
  .confirm {
    width: min(400px, 90vw);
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
  p { margin: 0; color: var(--dim); font-size: 12.5px; line-height: 1.45; }
  .actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
  .actions button { min-width: 72px; justify-content: center; }
  button.danger { background: var(--bad); border-color: var(--bad); color: var(--panel); }
</style>
