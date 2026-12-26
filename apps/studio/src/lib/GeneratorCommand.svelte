<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import type { ActiveListener } from "./generators.svelte";
  import { generatorCommand, generatorTarget } from "./run-command";

  let { listener, reveal }: { listener: ActiveListener; reveal: boolean } = $props();
  const target = $derived(generatorTarget(listener.address, listener.url, listener.hostname));
  let override = $state<string>();
  const host = $derived(override ?? target.host);
  let windows = $state(/win/i.test(navigator.platform));
  let feedback = $state("");
  const command = $derived(generatorCommand(host, target.port, !!listener.cert, listener.token, windows));
  const preview = $derived(reveal ? command : generatorCommand(host, target.port, !!listener.cert, "••••••••", windows));

  async function copy() {
    try {
      await navigator.clipboard.writeText(command);
      feedback = "Command copied";
    } catch {
      feedback = "Clipboard unavailable. Reveal the token and copy the command manually.";
    }
  }
</script>

<div class="command">
  <strong>Start a load generator</strong>
  {#if target.wildcard}
    <label>Controller host for the command
      <input placeholder="Reachable hostname or IP" value={host}
        oninput={e => { override = e.currentTarget.value; feedback = ""; }} />
    </label>
    <small>Use a name or address the generator can reach.</small>
  {:else if target.loopback}
    <small>This command works on this machine only. For remote generators, listen on a reachable interface.</small>
  {/if}
  {#if command}
    <code>{preview}</code>
    <div class="actions">
      <Dropdown aria-label="Generator shell" value={windows ? "powershell" : "bash"} onchange={shell => { windows = shell === "powershell"; feedback = ""; }}
        options={[{value:"bash", label:"Bash / Zsh"}, {value:"powershell", label:"PowerShell"}]}/>
      <button type="button" onclick={copy}>Copy command</button>
    </div>
    <small>Copy includes the token. Running the command may save it in shell history.</small>
    {#if feedback}<small role="status">{feedback}</small>{/if}
  {:else}
    <small>Enter a valid controller hostname or IP without a port.</small>
  {/if}
</div>

<style>
  .command { display:grid; gap:8px; margin:14px 0; padding:12px; border:1px solid var(--line); border-radius:8px }
  .actions { display:flex; gap:8px; align-items:center; justify-content:space-between; flex-wrap:wrap }
  code { white-space:pre-wrap; overflow-wrap:anywhere; user-select:text; line-height:1.55 }
  input { width:100%; box-sizing:border-box; padding:7px; margin-top:4px }
  small { color:var(--dim) }
  [role=status] { color:var(--text) }
</style>
