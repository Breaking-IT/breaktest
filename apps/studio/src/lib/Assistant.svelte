<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { proposalDiff } from "./assistant-diff";
  type Proposal = { id: string; path: string; expected: string; text: string; status: string };
  let { open = $bindable(false), path, text, onEdit }: { open?: boolean; path: string | null; text: string; onEdit: (next: string) => void } = $props();
  let agents = $state<string[]>([]), agent = $state(localStorage.getItem("bt-agent") ?? "codex");
  let allowScripts = $state(false);
  let prompt = $state("Inspect the selected node and fix its validation failures.");
  let run = $state<{ pid: number; status: string; output: string; exitCode: number | null } | null>(null);
  let proposals = $state<Proposal[]>([]), message = $state(""), busy = $state(false);
  let lastEdit = $state<{ before: string; after: string; path: string } | null>(null);
  async function refresh() {
    try { proposals = await invoke<Proposal[]>("bridge_proposals"); if (proposals.length) open = true; }
    catch (error) { message = String(error); }
  }
  onMount(() => {
    let disposed = false, unlisten: (() => void) | undefined;
    void invoke<string[]>("agent_list").then((found) => { agents = found; if (!found.includes(agent)) agent = found[0] ?? ""; }).catch(error => { message = String(error); });
    void listen("bt-agent-proposals", refresh).then((stop) => { if (disposed) stop(); else unlisten = stop; });
    void refresh();
    const timer = setInterval(() => {
      if (run?.status === "running") void invoke<typeof run>("agent_status", { pid: run.pid }).then(result => { run = result; }).catch(error => { message = String(error); });
    }, 1000);
    return () => { disposed = true; unlisten?.(); clearInterval(timer); };
  });
  async function decide(proposal: Proposal, status: "accepted" | "rejected") {
    try {
      if (status === "accepted" && (proposal.path !== path || proposal.expected !== text)) throw new Error("The document changed. Reject this proposal and ask the agent to refresh.");
      await invoke("bridge_resolve", { id: proposal.id, status, current: text });
      if (status === "accepted") { lastEdit = { before: text, after: proposal.text, path: path! }; onEdit(proposal.text); message = "Applied to the editor. Review and save when ready."; }
      await refresh();
    } catch (error) { message = String(error); await refresh(); }
  }
  async function launch() {
    busy = true; message = "";
    try {
      localStorage.setItem("bt-agent", agent);
      const result = await invoke<{ pid: number; log: string }>("agent_launch", { agent, prompt, allowScripts });
      run = { pid: result.pid, status: "running", output: "", exitCode: null };
      message = `Started ${agent} (PID ${result.pid}). Output: ${result.log}`;
    } catch (error) { message = String(error); }
    finally { busy = false; }
  }
</script>
{#if open}
  <div class="veil" role="presentation">
    <div class="panel" role="dialog" aria-modal="true" aria-label="Ask AI" tabindex="-1">
      <header><h2>Ask AI</h2><button onclick={() => open = false} aria-label="Close assistant">×</button></header>
      <p>Use an installed coding agent with the selected node, diagnostics and latest validation. Context can include request credentials and response bodies.</p>
      <label>Agent <select bind:value={agent} disabled={!agents.length}>{#each agents as name}<option value={name}>{name}</option>{/each}</select></label>
      {#if !agents.length}<p>No supported agent was found on PATH. Install or expose Codex or Claude Code, then restart Studio.</p>{/if}
      <label>Task <textarea rows="3" bind:value={prompt}></textarea></label>
      <label><input type="checkbox" bind:checked={allowScripts} /> Allow trusted scripts during validation and script probes</label>
      <button class="primary" onclick={launch} disabled={busy || !agent || !path || !prompt.trim()}>Start agent</button>
      {#if run}<details open={run.status === "failed"}><summary>Agent {run.status}{run.exitCode !== null ? ` (exit ${run.exitCode})` : ""}</summary><pre>{run.output || "Waiting for agent output…"}</pre></details>{/if}
      {#if message}<p role="status" class="message">{message}</p>{/if}
      {#if lastEdit && lastEdit.path === path && lastEdit.after === text}<button onclick={() => { onEdit(lastEdit!.before); lastEdit = null; message = "Agent edit undone in the editor."; }}>Undo last agent edit</button>{/if}
      {#each proposals as proposal (proposal.id)}
        {@const diff = proposalDiff(proposal.expected, proposal.text)}
        <article><h3>Proposed edit · line {diff.line}</h3><p>{proposal.path}</p>
          <div class="diff"><div><strong>Before</strong><pre>{diff.before || "(empty)"}</pre></div><div><strong>After</strong><pre>{diff.after || "(empty)"}</pre></div></div>
          <footer><button onclick={() => decide(proposal, "rejected")}>Reject</button><button class="primary" disabled={proposal.path !== path || proposal.expected !== text} onclick={() => decide(proposal, "accepted")}>Accept in editor</button></footer>
          {#if proposal.path !== path || proposal.expected !== text}<p>The plan changed since this proposal. Ask the agent to read it again.</p>{/if}
        </article>
      {/each}
    </div>
  </div>
{/if}
<style>
  .veil { position: fixed; inset: 0; background: #0007; display: grid; place-items: center; z-index: 30; }
  .panel { width: min(1000px, 92vw); max-height: 88vh; overflow: auto; padding: 20px; border: 1px solid var(--line); border-radius: 10px; background: var(--panel); color: var(--text); }
  header, footer { display: flex; align-items: center; justify-content: space-between; gap: 12px; } h2 { margin: 0; } p { color: var(--dim); font-size: 12px; } label { display: flex; gap: 10px; margin: 16px 0; } textarea { flex: 1; } .message { overflow-wrap: anywhere; }
  article { border-top: 1px solid var(--line); margin-top: 20px; padding-top: 10px; } .diff { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; } .diff > div { min-width: 0; } pre { max-height: 350px; overflow: auto; background: var(--bg); padding: 12px; font: 12px var(--mono); } footer { justify-content: flex-end; }
</style>
