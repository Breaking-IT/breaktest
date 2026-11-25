<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  // The store of recordings against the plan: recordings nothing uses, ids that are shared
  // by copies, and ids without a recording.
  import type { Backend } from "./backend";
  import RecordedMessage from "./RecordedMessage.svelte";
  import type { Recorded, RecordedStatus } from "./recorded";
  import { dropRequestId, requestIds } from "./typescript-plan";

  let { api, plan, buffers, text, fileName, onEdit, onClose }: {
    api: Backend; plan: string;
    /** The editor's unsaved text by file, as for a check. */
    buffers: () => Record<string, string>;
    /** The file in the editor, where shared ids can be given up. */
    text: string; fileName: string;
    onEdit: (text: string) => void; onClose: () => void;
  } = $props();

  let status = $state<RecordedStatus | null>(null);
  let message = $state("");
  let busy = $state(false);
  let dialog = $state<HTMLDivElement>();

  let selected = $state("");
  let recording = $state<Recorded | null>(null);
  let recordingError = $state("");
  let side = $state<"request" | "response">("request");
  $effect(() => {
    const id = selected;
    let current = true;
    recording = null;
    recordingError = "";
    if (id) void api.recordedRead(plan, id).then(value => {
      if (current) recording = value;
    }).catch(error => { if (current) recordingError = String(error); });
    return () => { current = false; };
  });

  async function refresh() {
    try { status = await api.recordedStatus(plan, buffers()); } catch (error) { message = String(error); }
  }
  // Read again when the text changes: an edit here, or one made behind the dialog.
  $effect(() => { void text; void refresh(); });
  $effect(() => { dialog?.focus(); });

  const size = (bytes: number) => (bytes < 1024 ? `${bytes} B` : bytes < 1048576 ? `${(bytes / 1024).toFixed(1)} KiB` : `${(bytes / 1048576).toFixed(1)} MiB`);
  const total = $derived(status ? status.stored.reduce((sum, [, bytes]) => sum + bytes, 0) : 0);
  const sizes = $derived(new Map(status?.stored ?? []));
  const here = $derived.by(() => { try { return requestIds(text); } catch { return []; } });
  const usesHere = (id: string) => here.filter((used) => used === id).length;

  async function clean() {
    if (!status?.orphaned.length || busy) return;
    const count = status.orphaned.length;
    if (!(await api.confirm(`Delete ${count} recording${count === 1 ? "" : "s"} that no request uses? Undo in the editor does not bring a recording back.`))) return;
    busy = true;
    try {
      const removed = await api.recordedClean(plan, buffers());
      message = `Removed ${removed.length} recording${removed.length === 1 ? "" : "s"}.`;
    } catch (error) { message = String(error); }
    busy = false;
    await refresh();
  }

  function giveUp(id: string, keepFirst: boolean) {
    try { onEdit(dropRequestId(text, id, keepFirst)); message = `Took id ${id} off ${keepFirst ? "the copies" : "the request"} in ${fileName}.`; } catch (error) { message = String(error); }
  }
</script>

<div class="backdrop" role="presentation" onclick={(event) => { if (event.target === event.currentTarget) onClose(); }}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Recordings" tabindex="-1" bind:this={dialog} onkeydown={(event) => { if (event.key === "Escape") { event.stopPropagation(); onClose(); } }}>
    <header><h3>Recordings</h3><button class="ghost" onclick={onClose} aria-label="Close">✕</button></header>
    <div class="content">
      {#if !status}
        <p class="dim" role="status">{message || "Reading the store…"}</p>
      {:else}
        <p class="dim small">HAR and JMX imports keep recorded exchanges, found by the request's <span class="mono">id</span>. Validate, then use <b>Compare</b> on the Request or Response tab of a request. The store is <span class="mono">{status.dir}</span>; runs and <span class="mono">bt pack</span> never read it.</p>
        <div class="tiles">
          <div><span class="dim">Recordings</span><b>{status.stored.length}</b></div>
          <div><span class="dim">On disk</span><b>{size(total)}</b></div>
          <div class:warn={status.orphaned.length > 0}><span class="dim">Not used</span><b>{status.orphaned.length}</b></div>
          <div class:warn={status.shared.length > 0}><span class="dim">Shared ids</span><b>{status.shared.length}</b></div>
          <div><span class="dim">Without recording</span><b>{status.missing.length}</b></div>
        </div>

        {#if status.stored.length}
          <section>
            <label>Browse recording <Dropdown aria-label="Browse recording" bind:value={selected}
              options={[{value:"", label:"Select an exchange"}, ...status.stored.map(([id]) => ({value:id, label:(status?.labels?.[id] ?? id) + " · " + id}))]} /></label>
            {#if recording}
              <p class="dim small">{recording.source} · {recording.startedAt}</p>
              <div class="heading"><button aria-pressed={side === "request"} onclick={() => side = "request"}>Request</button><button aria-pressed={side === "response"} onclick={() => side = "response"}>Response</button></div>
              <RecordedMessage recorded={recording} {side}/>
            {:else if recordingError}<p role="alert">{recordingError}</p>{/if}
          </section>
        {/if}
        <section>
          <div class="heading"><h4>Orphaned recordings</h4><button disabled={!status.orphaned.length || status.planErrors || busy} onclick={clean}>Remove orphaned recordings</button></div>
          {#if status.uncertain?.length}<p class="note">These requests have an id that cannot be read from the code, so it is not known which recordings are in use. Give them a literal <code>id</code> before removing recordings:</p><ul class="note">{#each status.uncertain as where}<li><code>{where}</code></li>{/each}</ul>
          {:else if status.planErrors}<p class="note">The project has errors, so the requests it has are not known for sure. Fix them before removing recordings.</p>{/if}
          {#if status.orphaned.length}
            <p class="dim small">No request names these: the request was deleted, or lost its <span class="mono">id</span>. Unsaved changes count.</p>
            <ul class="ids">{#each status.orphaned as id}<li><span class="mono">{id}</span><span class="dim">{size(sizes.get(id) ?? 0)}</span></li>{/each}</ul>
          {:else}<p class="dim small">No orphaned recordings.</p>{/if}
        </section>

        {#if status.shared.length}
          <section>
            <h4>Ids used by more than one request</h4>
            <p class="dim small">A copied or pasted request still carries the id of the original, so both show the same recording. Keep it on the request it was recorded for.</p>
            <ul class="ids">
              {#each status.shared as id}
                <li>
                  <span class="mono">{id}</span>
                  <span class="dim">{usesHere(id)} in {fileName}</span>
                  <span class="spacer"></span>
                  {#if usesHere(id) > 1}<button class="small" onclick={() => giveUp(id, true)} title="The first request keeps the id">Keep on the first, drop from copies</button>
                  {:else if usesHere(id) === 1}<button class="small" onclick={() => giveUp(id, false)} title="The request in another file keeps the id">Drop from the request in this file</button>
                  {:else}<span class="dim small">open a file that uses it</span>{/if}
                </li>
              {/each}
            </ul>
          </section>
        {/if}

        {#if status.missing.length}
          <section>
            <h4>Requests without their recording</h4>
            <p class="dim small">These ids are in the plan but not in the store (the folder was not copied or committed, or the recording was removed). The requests run as always; there is nothing to compare them with.</p>
            <ul class="ids">{#each status.missing as id}<li><span class="mono">{id}</span></li>{/each}</ul>
          </section>
        {/if}
        {#if message}<p role="status">{message}</p>{/if}
      {/if}
    </div>
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / 0.4); display: grid; place-items: center; z-index: 10; }
  .dialog { width: min(680px, 94vw); max-height: 88vh; display: flex; flex-direction: column; background: var(--panel); border: 1px solid var(--line); border-radius: 12px; box-shadow: 0 18px 50px rgb(0 0 0 / 0.4); outline: none; }
  header { display: flex; align-items: center; padding: 12px 16px; border-bottom: 1px solid var(--line); }
  h3 { margin: 0; flex: 1; font-size: 14px; }
  .content { overflow: auto; padding: 12px 16px 16px; user-select: text; -webkit-user-select: text; }
  .tiles { display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); gap: 8px; margin: 10px 0 4px; }
  .tiles div { display: flex; flex-direction: column; background: var(--bg); border: 1px solid var(--line); border-radius: 8px; padding: 6px 10px; font-size: 11px; }
  .tiles b { font-size: 17px; font-variant-numeric: tabular-nums; }
  .tiles .warn b { color: var(--warn); }
  section { margin-top: 16px; }
  .heading { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  h4 { margin: 0 0 4px; font-size: 13px; }
  .ids { list-style: none; margin: 6px 0 0; padding: 0; border: 1px solid var(--line); border-radius: 6px; background: var(--bg); max-height: 200px; overflow: auto; }
  .ids li { display: flex; align-items: center; gap: 12px; padding: 4px 10px; border-bottom: 1px solid var(--line); font-size: 12px; }
  .ids li:last-child { border-bottom: 0; }
  .spacer { flex: 1; }
  .note { margin: 6px 0; padding: 6px 10px; border-radius: 6px; background: color-mix(in srgb, var(--warn) 12%, transparent); font-size: 12px; }
  .small { font-size: 12px; }
  .mono { font-family: var(--mono); }
  p { margin: 4px 0; }
</style>
