<script lang="ts">
  import type { Diagnostic } from "./backend.ts";
  import { problemKey } from "./problems.ts";

  let { active, ignored, confirmed, accepted, onConfirm, onAccept, last, fileLabel, onGo, onIgnore, onRestore, onClose }: {
    active: Diagnostic[];
    confirmed: string[];
    accepted: string[];
    onConfirm: (problem: Diagnostic) => void;
    onAccept: (problem: Diagnostic) => void;
    ignored: Diagnostic[];
    last: string | null;
    fileLabel: (file: string) => string;
    onGo: (problem: Diagnostic) => void;
    onIgnore: (problem: Diagnostic) => void;
    onRestore: (problem: Diagnostic) => void;
    onClose: () => void;
  } = $props();

  function show(dialog: HTMLDialogElement) {
    dialog.showModal();
    (dialog.querySelector<HTMLButtonElement>(".problem[aria-current]") ??
      dialog.querySelector<HTMLButtonElement>(".problem"))?.focus();
  }
</script>

<dialog aria-labelledby="problems-title" use:show oncancel={onClose}>
  <header>
    <h2 id="problems-title">Problems</h2>
    <button onclick={onClose}>Close</button>
  </header>
  <div class="list">
    {#if active.length}
      {@render entries(active, false)}
    {:else}
      <p class="dim">No active problems.</p>
    {/if}
    {#if ignored.length}
      <details>
        <summary>{ignored.some(p => p.code === "slow-extractor" && accepted.includes(problemKey(p))) ? "Ignored or accepted" : "Ignored"} ({ignored.length})</summary>
        {#if ignored.some(problem => problem.severity === "error")}
          <p class="dim">Ignored errors can still prevent a run or validation.</p>
        {/if}
        {@render entries(ignored, true)}
      </details>
    {/if}
  </div>
</dialog>

{#snippet entries(problems: Diagnostic[], isIgnored: boolean)}
  <ul>
    {#each problems as problem (problemKey(problem))}
      <li>
        <button class="ghost problem" aria-current={last === problemKey(problem) ? "true" : undefined} onclick={() => onGo(problem)}>
          <span class="severity" class:bad={problem.severity === "error"} class:warn={problem.severity === "warning"}>{problem.severity}</span>
          <span class="description">
            <span>{problem.message}</span>
            <small class="dim">{fileLabel(problem.file)}{problem.line ? `:${problem.line}${problem.column ? `:${problem.column}` : ""}` : ""}</small>
          </span>
        </button>
        {#if problem.code === "slow-extractor"}
          {@const reviewed = confirmed.includes(problemKey(problem))}
          {#if !isIgnored}
            <button aria-pressed={reviewed} title="Mark as reviewed and keep this warning visible" onclick={() => onConfirm(problem)}>{reviewed ? "Confirmed" : "Confirm"}</button>
            <button title="Accept this cost for this project until restored" onclick={() => onAccept(problem)}>Accept</button>
          {:else if accepted.includes(problemKey(problem))}
            <small class="dim">Accepted</small>
          {/if}
        {/if}
        <button title={!isIgnored && problem.code === "slow-extractor" ? "Hide until this project is reopened" : undefined} onclick={() => isIgnored ? onRestore(problem) : onIgnore(problem)} aria-label={`${isIgnored ? "Restore" : "Ignore"}: ${problem.message}`}>{isIgnored ? "Restore" : "Ignore"}</button>
      </li>
    {/each}
  </ul>
{/snippet}

<style>
  dialog { width: min(720px, 92vw); padding: 0; max-height: 84vh; border: 1px solid var(--line); border-radius: 10px; background: var(--panel); color: var(--text); overflow: hidden; }
  dialog::backdrop { background: #0006; }
  header { display: flex; justify-content: space-between; align-items: center; gap: 12px; padding: 12px 16px; border-bottom: 1px solid var(--line); }
  h2 { margin: 0; font-size: 17px; }
  .list { max-height: calc(84vh - 58px); overflow: auto; padding: 4px 16px 12px; }
  ul { margin: 0; padding: 0; list-style: none; }
  li { display: flex; align-items: center; gap: 8px; padding: 5px 0; border-bottom: 1px solid var(--line); }
  .problem { flex: 1; min-width: 0; align-items: flex-start; white-space: normal; text-align: left; }
  .problem:hover, .problem[aria-current] { background: var(--select); }
  .severity { flex: none; width: 7ch; text-transform: capitalize; font-size: 12px; }
  .description { display: grid; gap: 3px; overflow-wrap: anywhere; }
  details { padding: 10px 0 2px; }
  summary { cursor: pointer; }
</style>
