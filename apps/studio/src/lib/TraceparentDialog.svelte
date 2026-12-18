<script lang="ts">
  import { emit } from "@tauri-apps/api/event";

  let { reply, onDone }: { reply: string; onDone: () => void } = $props();
  const options = [
    { id: "generate", label: "Generate unique IDs", detail: "Keep related requests together. Give each user a new trace ID per iteration and each request a fresh span ID." },
    { id: "remove", label: "Remove", detail: "Send requests without the recorded trace headers." },
    { id: "recorded", label: "As recorded", detail: "Reuse the original trace and span IDs on every run." },
  ] as const;
  type Choice = typeof options[number]["id"];
  let selected = $state<Choice>("generate");
  let busy = $state(false);
  let error = $state("");
  function open(dialog: HTMLDialogElement) { dialog.showModal(); }
  async function answer(choice: Choice | "cancel") {
    if (busy) return;
    busy = true;
    try {
      await emit(reply, choice);
      onDone();
    } catch (reason) {
      error = String(reason);
      busy = false;
    }
  }
</script>

<dialog use:open aria-labelledby="trace-title" oncancel={event => { event.preventDefault(); void answer("cancel"); }}>
  <header>
    <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" aria-hidden="true">
      <circle cx="5" cy="5" r="2.5"/><circle cx="19" cy="11" r="2.5"/><circle cx="19" cy="19" r="2.5"/>
      <path d="M5 7.5V15a4 4 0 0 0 4 4h7.5M5 8a3 3 0 0 0 3 3h8.5"/>
    </svg>
    <h3 id="trace-title">Import traceparent headers</h3>
  </header>
  <form onsubmit={event => { event.preventDefault(); void answer(selected); }}>
    <fieldset disabled={busy}>
      <legend>How should Studio handle these headers during replay?</legend>
      {#each options as option (option.id)}
        <label class:chosen={selected === option.id}>
          <input type="radio" name="traceparent" value={option.id} bind:group={selected} />
          <span><strong>{option.label}</strong>{option.detail}</span>
        </label>
      {/each}
    </fieldset>
    <p>Matching <code>request-id</code> headers follow this choice.</p>
    {#if error}<p role="alert">{error}</p>{/if}
    <footer>
      <button type="button" disabled={busy} onclick={() => answer("cancel")}>Cancel</button>
      <button class="primary" type="submit" disabled={busy}>Import</button>
    </footer>
  </form>
</dialog>

<style>
  dialog { width: min(458px, 90vw); padding: 0; color: var(--text); background: var(--panel); border: 1px solid var(--line); border-radius: 12px; box-shadow: 0 16px 48px #0005; }
  dialog::backdrop { background: #0006; }
  header, footer { display: flex; align-items: center; gap: 10px; padding: 14px 18px; }
  header { border-bottom: 1px solid var(--line); }
  svg { color: var(--accent); }
  h3 { margin: 0; font-size: 15px; font-weight: 600; }
  fieldset { margin: 16px 18px 0; border: 0; padding: 0; }
  legend { padding: 0 0 4px; font-size: 13px; }
  label { display: flex; align-items: flex-start; gap: 10px; margin-top: 8px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 7px; cursor: pointer; color: var(--dim); font-size: 12px; line-height: 1.45; }
  label:hover { background: var(--raised); }
  label.chosen { background: color-mix(in srgb, var(--accent) 9%, var(--panel)); border-color: var(--accent); }
  input { accent-color: var(--accent); margin: 2px 0 0; width: 14px; height: 14px; flex: none; }
  strong { display: block; color: var(--text); font-size: 13px; font-weight: 600; margin-bottom: 2px; }
  p { color: var(--dim); margin: 12px 18px 16px; font-size: 12px; }
  p[role="alert"] { color: var(--bad); }
  code { font-family: var(--mono); }
  footer { justify-content: flex-end; border-top: 1px solid var(--line); }
  button { min-width: 76px; justify-content: center; }
</style>
