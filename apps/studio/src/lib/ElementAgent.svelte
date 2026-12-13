<script lang="ts">
  import { tick } from "svelte";
  import type { OutlineNode } from "./backend";
  import type { AskAgent } from "./inline-agent";
  import { inspectorField, type elementReference } from "./element-agent";

  let { reference, ask }: {
    reference: (node: OutlineNode, field: string) => Promise<ReturnType<typeof elementReference>>;
    ask: AskAgent;
  } = $props();

  let dialog: HTMLDialogElement;
  let question = $state(""), error = $state(""), busy = $state(false);
  let ref = $state<ReturnType<typeof elementReference>>();
  let target = $state<{ node: OutlineNode; field: string; x: number; y: number }>();
  let menu = $state(false);

  export function inspector(event: MouseEvent, node: OutlineNode | null) {
    if (!node || !("source" in node) || event.defaultPrevented || event.shiftKey) return;
    event.preventDefault();
    open(node, event.clientX, event.clientY, inspectorField(event.target), true);
  }

  export function open(node: OutlineNode, x: number, y: number, field = "", showMenu = false) {
    target = { node, field, x, y };
    menu = showMenu;
    question = error = "";
    ref = undefined;
    busy = false;
    if (menu) void show();
    else void prompt();
  }

  async function show() {
    await tick();
    if (!target || !dialog) return;
    if (!dialog.open) dialog.showModal();
    dialog.querySelector<HTMLElement>(menu ? "button" : "input")?.focus();
  }

  async function prompt() {
    const request = target;
    if (!request) return;
    menu = false;
    void show();
    try {
      const result = await reference(request.node, request.field);
      if (target === request) ref = result;
    } catch (e) {
      if (target === request) error = String(e);
    }
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!ref || busy || !question.trim()) return;
    busy = true;
    const request = target;
    const sent = await ask(question.trim() + "\n\n" + ref.context);
    if (request !== target) return;
    busy = false;
    if (sent) dialog.close();
    else error = "Could not send. Check Chat and retry.";
  }
</script>

<dialog bind:this={dialog} aria-label="Ask Agent" class:menu
  style:--x="{target?.x ?? 0}px" style:--y="{target?.y ?? 0}px"
  onclose={() => target = undefined}
  onpointerdown={e => { if (e.target === dialog) dialog.close(); }}>
  {#if target}
    {#if menu}
      <button onclick={prompt}>Ask Agent…<kbd>{navigator.platform.includes("Mac") ? "⌘J" : "Ctrl+J"}</kbd></button>
    {:else}
      <form onsubmit={submit}>
        <strong>Ask Agent · {target.node.label}</strong>
        {#if target.field}<span>{target.field}</span>{/if}
        {#if ref}
          <details><summary>{ref.location}</summary><pre>{ref.context}</pre></details>
        {/if}
        <input aria-label="Question about element" placeholder="Ask about this element…" maxlength="2000" bind:value={question} readonly={busy} />
        {#if error}<span class="bad" role="alert">{error}</span>{/if}
        <footer>
          <button type="button" class="ghost" onclick={() => dialog.close()}>Cancel</button>
          <button class="primary" disabled={!ref || busy || !question.trim()}>Send</button>
        </footer>
      </form>
    {/if}
  {/if}
</dialog>

<style>
  dialog {
    position:fixed; margin:0; padding:0; width:min(440px, 95vw); max-height: min(460px, 90vh);
    inset:var(--y) auto auto var(--x);
    translate:min(0px, 100vw - 100% - 10px - var(--x)) min(0px, 100vh - 100% - 10px - var(--y));
    border:1px solid var(--line); border-radius:8px; background:var(--raised);
    color:var(--text); box-shadow:0 10px 30px rgb(0 0 0 / 25%); font:13px var(--sans);
  }
  dialog::backdrop { background:transparent; }
  dialog.menu { width:175px; }
  .menu kbd { float:right; color:var(--dim); }
  .menu button { width:100%; text-align:left; padding:8px 12px; }
  form { padding:14px; display:grid; grid-template-columns:minmax(0, 1fr); gap:9px; }
  strong, span, summary { overflow:hidden; white-space:nowrap; text-overflow:ellipsis; }
  summary { cursor:pointer; color:var(--dim); font-size:12px; }
  pre { font:12px var(--mono); white-space:pre-wrap; overflow-wrap:anywhere; max-height:170px; overflow:auto; }
  footer { display:flex; justify-content:flex-end; gap:6px; }
</style>
