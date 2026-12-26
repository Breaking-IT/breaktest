<script lang="ts">
  // Asked when Studio is closed while it still has EC2 machines: it cannot list or
  // terminate them after a restart, so this is the last chance to do it from here.
  import { invoke } from "@tauri-apps/api/core";
  import type { GeneratorSession } from "./generators.svelte";

  let { session, onCancel }: { session: GeneratorSession; onCancel: () => void } = $props();
  const cloud = $derived(session.cloud);
  const count = $derived(Object.keys(cloud.machines).length);
  const blocked = $derived(
    cloud.pending ? "Wait until AWS answers the launch request before terminating."
    : session.busy ? "A test is running on the load generators. Stop it before terminating."
    : "");
  let working = $state(false);
  let problem = $state("");

  async function close() {
    try { await invoke("cloud_close"); }
    catch (e) { problem = String(e); }
  }
  async function terminate() {
    working = true;
    problem = "";
    const total = count;
    await cloud.terminateAll();
    working = false;
    const left = Object.values(cloud.machines);
    if (!left.length) await close();
    else problem = `Could not terminate ${left.length} of ${total}. ${left.find(m => m.error)?.error ?? "Try again."}`;
  }
  function open(dialog: HTMLDialogElement) { dialog.showModal(); }
</script>

<dialog use:open aria-labelledby="close-studio-title" aria-describedby="close-studio-text"
  oncancel={e => { e.preventDefault(); if (!working) onCancel(); }}>
  <h3 id="close-studio-title">
    {count === 1 ? "1 EC2 machine is still running" : count ? `${count} EC2 machines are still running` : "EC2 machines may still be running"}
  </h3>
  <div id="close-studio-text">
    <p>AWS keeps charging for them. After closing, Studio can no longer show or terminate them. You would have to do that in the AWS console.</p>
    <p>They are set to shut down two hours after they started, but a reboot or a failed startup can prevent that.</p>
    {#if blocked}<p role="status">{blocked}</p>{/if}
    {#if problem}<p class="bad" role="alert">{problem}</p>{/if}
  </div>
  <div class="actions">
    <button type="button" disabled={working} onclick={onCancel}>Cancel</button>
    <button type="button" disabled={working} onclick={() => void close()}>Leave running and close</button>
    {#if count}
      <button type="button" class="danger" disabled={working || !!blocked || cloud.stopping} onclick={() => void terminate()}>
        {working ? "Terminating…" : "Terminate and close"}
      </button>
    {/if}
  </div>
</dialog>

<style>
  dialog { width: min(480px, 90vw); box-sizing: border-box; padding: 16px 18px 14px; background: var(--panel); color: var(--text); border: 1px solid var(--line); border-radius: 10px; }
  dialog::backdrop { background: #0006; }
  h3 { margin: 0 0 6px; font-size: 14px; font-weight: 600; }
  p { margin: 0 0 8px; color: var(--dim); font-size: 12.5px; line-height: 1.45; overflow-wrap: anywhere; }
  .bad { color: var(--bad); }
  .actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; margin-top: 16px; }
  .danger { background: var(--bad); border-color: var(--bad); color: var(--panel); }
</style>
