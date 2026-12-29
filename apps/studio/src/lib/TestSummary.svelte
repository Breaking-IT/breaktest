<script lang="ts">
  import { isDesktop, type Backend } from "./backend";
  import { renderSummary } from "./summary-markdown";
  import { onMount, tick } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import type { ChatState } from "./agent-chat";

  let { api, plan, id, rows, onAnalyze }: {
    onAnalyze?: (project:string, id:string) => Promise<void>;
    api?: Backend | null; plan?: string | null; id?: string;
    rows: (string | number | undefined | null)[][];
  } = $props();

  let dialog: HTMLDialogElement;
  let editor: HTMLTextAreaElement | undefined = $state();
  let saved = $state(""), draft = $state(""), error = $state("");
  let editing = $state(false), preview = $state(false), saving = $state(false);
  let ready = $state(false), loading = $state(false);
  const hasText = $derived(Boolean(saved.trim()));
  const html = $derived(ready ? renderSummary(editing ? draft : saved) : "");
  let request = 0;

  onMount(() => {
    void refresh();
    if (!isDesktop || !id) return;
    const off = listen<ChatState>("bt-agent-chat", ({payload}) => {
      if (payload.path === plan && !payload.running && !editing) void refresh();
    });
    return () => { void off.then(unlisten => unlisten()); };
  });

  function open() {
    // Repeated Escape can close the dialog without asking. Reopen the unsaved draft.
    if (editing) { dialog.showModal(); return; }
    preview = ready = false;
    error = "";
    dialog.showModal();
    void refresh(true);
  }

  async function refresh(showLoading = false) {
    if (!api || !plan || !id) return;
    const current = ++request;
    if (showLoading) loading = true;
    try {
      const text = await api.resultSummary(plan, id);
      if (current === request && !editing) {
        saved = text;
        ready = true;
        error = "";
      }
    } catch (e) {
      if (current === request && loading) error = String(e);
    } finally {
      if (current === request) loading = false;
    }
  }

  let drafting = $state(false);
  async function analyze() {
    if (!onAnalyze || !plan || !id || drafting) return;
    drafting = true;
    // Release modal focus before Chat focuses its composer.
    dialog.close();
    try {
      await onAnalyze(plan, id);
    } catch (e) {
      error = String(e);
      if (dialog?.isConnected) dialog.showModal();
    } finally { drafting = false; }
  }

  async function edit() {
    ++request;
    if (!editing) draft = saved;
    editing = true;
    preview = false;
    await tick();
    editor?.focus();
  }

  async function cancel() {
    if (saving) return;
    if (!editing) { dialog.close(); return; }
    if (draft !== saved && !(await api?.confirm({
      title: "Leave the summary without saving your changes?", confirm: "Discard changes", cancel: "Keep editing", danger: true,
    }))) return;
    editing = preview = false;
    error = "";
    void refresh();
  }

  async function save() {
    if (!api || !plan || !id || saving) return;
    saving = true;
    error = "";
    try {
      await api.editResult(plan, { action: "summary", id, previous: saved, markdown: draft });
      saved = draft;
      editing = preview = false;
    } catch (e) { error = String(e); }
    finally { saving = false; }
  }
</script>

<button disabled={drafting} onclick={open} aria-haspopup="dialog"
  title={hasText ? "View test summary · Contains notes" : "View test summary"}
  aria-label={hasText ? "Summary with notes" : "Summary"}>
  {#if hasText}<span class="accent" aria-hidden="true"></span>{/if}Summary
</button>
<dialog bind:this={dialog} aria-label="Test summary" oncancel={e => { e.preventDefault(); cancel(); }}>
  <header>
    <h2>Test summary</h2>
    {#if editing}
      <button disabled={saving} onclick={() => preview ? edit() : preview = true}>{preview ? "Write" : "Preview"}</button>
    {:else}
      {#if ready}
        {#if onAnalyze}
          <button onclick={analyze} title="Review a prompt in Chat before sending it">AI Analysis</button>
        {/if}
        <button onclick={edit}>{saved.trim() ? "Edit summary" : "Add summary"}</button>
      {/if}
      <button class="ghost" aria-label="Close summary" onclick={cancel}>×</button>
    {/if}
  </header>
  <div class="body" class:writing={editing && !preview}>
    {#if loading}
      <p class="dim">Loading summary…</p>
    {:else if editing && !preview}
      <textarea bind:this={editor} bind:value={draft} disabled={saving} aria-label="Summary in Markdown"
        placeholder="Write your findings in Markdown…"></textarea>
    {:else if html}
      <article>{@html html}</article>
    {:else if ready}
      <p class="dim">{editing ? "Nothing to preview yet." : "Write a summary in Markdown or ask Chat to add findings from this run."}</p>
    {/if}
    {#if error}<p role="alert">{error}</p>{/if}
    {#if rows.length}
      <details open={!editing && !saved.trim()}>
        <summary>Run details</summary>
        <dl>{#each rows as [label, value]}<dt>{label}</dt><dd>{value}</dd>{/each}</dl>
      </details>
    {/if}
  </div>
  {#if editing}
    <footer>
      <button onclick={cancel} disabled={saving}>Cancel</button>
      <button class="primary" onclick={save} disabled={saving || draft === saved}>{saving ? "Saving…" : "Save summary"}</button>
    </footer>
  {/if}
</dialog>

<style>
  .accent{display:inline-block;width:8px;height:8px;margin-right:7px;vertical-align:1px;border-radius:50%;background:var(--accent)}
  dialog{box-sizing:border-box;width:min(1280px,94vw);height:90vh;padding:0;border:1px solid var(--line);border-radius:10px;background:var(--panel);color:var(--text)}
  dialog[open]{display:flex;flex-direction:column;overflow:hidden}
  dialog::backdrop{background:#0008}
  header,footer{flex:none;display:flex;align-items:center;gap:8px;padding:12px 20px}
  header{border-bottom:1px solid var(--line)}
  footer{justify-content:flex-end;border-top:1px solid var(--line)}
  h2{margin:0 auto 0 0;font-size:18px}
  .body{flex:1;min-height:0;padding:16px 20px;overflow:auto;user-select:text;line-height:1.55;overflow-wrap:anywhere}
  .writing{display:flex;flex-direction:column;gap:12px}
  .writing > :is(details,p){flex:none}
  textarea{box-sizing:border-box;width:100%;flex:1;min-height:30vh;resize:none;font:14px/1.6 monospace;padding:12px}
  [role=alert]{color:var(--bad)}
  details{background:var(--bg);padding:10px 14px;border-radius:6px;font-size:13px}
  summary{cursor:pointer;font-weight:600}
  dl{display:grid;grid-template-columns: minmax(0, 2fr) minmax(0, 3fr);gap:5px 16px;margin-bottom:0}
  dt{color:var(--dim)} dd{margin:0}
  article{overflow:auto;margin-bottom:16px}
  article :global(> :first-child){margin-top:0}
  article :global(pre){overflow:auto;background:var(--bg);padding:10px}
  article :global(table){border-collapse:collapse;width:100%}
  article :global(th),article :global(td){padding:6px 10px;border:1px solid var(--line)}
</style>
