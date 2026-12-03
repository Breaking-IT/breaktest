<script lang="ts">
  /** The offer of a newer Studio and its install: the download's progress, the installer
   * (which asks for administrator rights), how it failed, and the restart (update.ts); at the
   * next start, how the last install ended. */
  import { STARTING_TEXT, busy, dialogTitle, downloaded, installingText, type UpdateState } from "./update";

  let { state, blocked = "", unsaved = "", onInstall, onCancel, onClose, onPage }: {
    state: UpdateState;
    /** Why Install cannot start now (a run in progress), or "". */
    blocked?: string;
    /** What Install does first about unsaved changes, or "". */
    unsaved?: string;
    onInstall: () => void;
    onCancel: () => void;
    onClose: () => void;
    onPage: (page: "download" | "changes") => void;
  } = $props();

  // Every phase but `reported` has a check (App opens the dialog with one or with a report).
  const check = $derived(state.check!);
  const windows = navigator.userAgent.includes("Windows");
  const percent = $derived(state.total > 0 ? Math.min(100, (state.done / state.total) * 100) : undefined);
  function show(el: HTMLDialogElement) { el.showModal(); }
</script>

<dialog use:show aria-labelledby="update-title" oncancel={(e) => { e.preventDefault(); if (!busy(state)) onClose(); }}>
  <h2 id="update-title">{dialogTitle(state)}</h2>
  {#if state.phase === "reported" && state.report}
    {@const report = state.report}
    <p class={report.kind === "updated" ? "" : "bad"} role={report.kind === "updated" ? "status" : "alert"}>{report.message}</p>
    {#if report.kind === "updated"}
      <p><button class="link" onclick={() => onPage("changes")}>What's new</button></p>
      <footer><button class="primary" onclick={onClose}>OK</button></footer>
    {:else}
      {#if report.retry && blocked}<p class="dim">{blocked}</p>{:else if report.retry && unsaved}<p class="dim">{unsaved}</p>{/if}
      <footer>
        {#if report.kind === "failed" || (report.retry && !report.installable)}<button onclick={() => onPage("download")}>Open download page</button>{/if}
        <button onclick={onClose}>Close</button>
        {#if report.retry && report.installable}<button class="primary" disabled={!!blocked} onclick={onInstall}>Try again</button>{/if}
      </footer>
    {/if}
  {:else if state.phase === "offer"}
    {#if check.installable}
      <p>The installer needs administrator rights: {windows ? "Windows asks for permission" : "enter your password when asked"}. Studio closes and starts again when it is done.</p>
    {:else}
      <p>This Studio cannot install updates itself{check.reason ? ` (${check.reason})` : ""}. Download the installer from the download page.</p>
    {/if}
    <p><button class="link" onclick={() => onPage("changes")}>What's new</button></p>
    {#if check.installable && blocked}<p class="dim">{blocked}</p>{:else if check.installable && unsaved}<p class="dim">{unsaved}</p>{/if}
    <footer>
      <button onclick={onClose}>Later</button>
      {#if check.installable}
        <button class="primary" disabled={!!blocked} onclick={onInstall}>Install and restart</button>
      {:else}
        <button class="primary" onclick={() => onPage("download")}>Open download page</button>
      {/if}
    </footer>
  {:else if state.phase === "downloading"}
    <p>Downloading the installer…</p>
    <progress max="100" value={percent} aria-label="Download progress"></progress>
    <p class="dim">{downloaded(state.done, state.total)}</p>
    <footer><button onclick={onCancel}>Cancel</button></footer>
  {:else if state.phase === "installing"}
    <p>{installingText(windows)}</p>
    <progress aria-label="Installing"></progress>
  {:else if state.phase === "failed"}
    <p class="bad" role="alert">{state.error}</p>
    <footer>
      <button onclick={() => onPage("download")}>Open download page</button>
      <button onclick={onClose}>Close</button>
      <button class="primary" disabled={!!blocked} onclick={onInstall}>Try again</button>
    </footer>
  {:else if state.phase === "restarting"}
    <p>Restarting…</p>
  {:else if state.phase === "starting"}
    <p role="status">{STARTING_TEXT}</p>
    <progress aria-label="Starting the installer"></progress>
  {/if}
</dialog>

<style>
  dialog { width: min(440px, 90vw); box-sizing: border-box; padding: 20px; border: 1px solid var(--line); border-radius: 10px; color: var(--text); background: var(--panel); }
  dialog::backdrop { background: #0008; }
  h2 { font-size: 18px; margin: 0 0 12px; }
  p { margin: 8px 0; }
  progress { width: 100%; }
  footer { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
  .link { padding: 0; background: transparent; border: 0; color: var(--accent); text-decoration: underline; text-underline-offset: 2px; cursor: pointer; }
  .dim { color: var(--dim); }
  .bad { color: var(--bad); overflow-wrap: anywhere; }
</style>
