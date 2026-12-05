<script lang="ts">
  // Command palette: every action and every step of the plan, reachable by typing.
  export type Command = { id: string; title: string; hint?: string; keys?: string; run: () => void };

  let { commands, onClose, placeholder = "Type a command or the name of a step…" }: { placeholder?: string; commands: Command[]; onClose: () => void } = $props();

  let query = $state("");
  let index = $state(0);
  let input: HTMLInputElement;

  // Every word typed must appear somewhere in the title or hint.
  const matches = $derived.by(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return commands.filter((c) => words.every((w) => `${c.title} ${c.hint ?? ""}`.toLowerCase().includes(w))).slice(0, 60);
  });

  $effect(() => {
    query;
    index = 0;
  });

  $effect(() => input?.focus());

  function key(event: KeyboardEvent) {
    if (event.key === "Escape") onClose();
    else if (event.key === "ArrowDown") index = Math.min(index + 1, matches.length - 1);
    else if (event.key === "ArrowUp") index = Math.max(index - 1, 0);
    else if (event.key === "Enter" && matches[index]) {
      const chosen = matches[index];
      onClose();
      chosen.run();
    } else return;
    event.preventDefault();
    event.stopPropagation();
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={onClose}>
  <div class="palette" onclick={(e) => e.stopPropagation()}>
    <input bind:this={input} bind:value={query} {placeholder} onkeydown={key} />
    <ul>
      {#each matches as command, i (command.id)}
        <li>
          <button class="ghost" class:active={i === index} onmousemove={() => (index = i)} onclick={() => (onClose(), command.run())}>
            <span>{command.title}</span>
            {#if command.hint}<span class="dim hint">{command.hint}</span>{/if}
            {#if command.keys}<kbd>{command.keys}</kbd>{/if}
          </button>
        </li>
      {/each}
      {#if matches.length === 0}<li class="dim none">Nothing matches.</li>{/if}
    </ul>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 0.35);
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding-top: 12vh;
    z-index: 10;
  }

  .palette {
    width: min(620px, 92vw);
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 10px;
    box-shadow: 0 18px 50px rgb(0 0 0 / 0.4);
    overflow: hidden;
  }

  input {
    width: 100%;
    border: none;
    border-bottom: 1px solid var(--line);
    border-radius: 0;
    padding: 12px 14px;
    font-size: 14px;
    background: transparent;
  }

  input:focus-visible {
    outline: none;
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 4px;
    max-height: 46vh;
    overflow: auto;
  }

  li button {
    width: 100%;
    justify-content: flex-start;
    padding: 6px 10px;
  }

  li button.active {
    background: var(--select);
  }

  .hint {
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  kbd {
    margin-left: auto;
  }

  .none {
    padding: 10px;
  }
</style>
