<script lang="ts">
  // What a tab shows (Design, Run or Results) with the chat panel beside it. The panel is one
  // and the same under every tab and stays mounted while hidden, so its chats keep working.
  import type { Snippet } from "svelte";
  import { drag } from "./pointer-drag";
  let { children, chat, open = false, left = false }: { children: Snippet; chat: Snippet; open?: boolean;
    /** The panel on the left: the side the plan explorer is not on. */
    left?: boolean } = $props();
  const DEFAULT = 360, MIN = 280;
  let width = $state(DEFAULT);
  let host: HTMLDivElement;
  /** The panel's default width again (Reset layout). */
  export function reset() { width = DEFAULT; }
  const clamp = (value: number) => Math.max(MIN, Math.min(host.clientWidth * .55, value));
  function resize(event: PointerEvent) {
    const initial = width;
    drag(event, dx => width = clamp(initial + (left ? dx : -dx)));
  }
  function keys(event: KeyboardEvent) {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    width = clamp(width + ((event.key === "ArrowLeft") === left ? -20 : 20));
  }
</script>

<div class="dock" class:left bind:this={host}>
  <div class="shown">{@render children()}</div>
  {#if open}<button class="divider" aria-label="Resize chat" title="Drag to resize; arrow keys adjust width" onpointerdown={resize} onkeydown={keys}></button>{/if}
  <aside class="chat" class:closed={!open} style:width="{width}px">{@render chat()}</aside>
</div>

<style>
  .dock { display: flex; min-width: 0; min-height: 0; overflow: hidden; }
  .dock.left { flex-direction: row-reverse; }
  /* One cell that the tab's content fills, as it filled the window's middle row before. */
  .shown { flex: 1; min-width: 0; min-height: 0; display: grid; grid-template: minmax(0, 1fr) / minmax(0, 1fr); }
  .chat { flex: none; min-width: 280px; max-width: 55%; min-height: 0; border-left: 1px solid var(--line); }
  .left > .chat { border-left: 0; border-right: 1px solid var(--line); }
  .chat, .left .chat { border-color: color-mix(in srgb,var(--accent) 32%,var(--line)); }
  .closed { display: none; }
  .divider { width: 6px; padding: 0; flex: none; border: 0; border-radius: 0; background: var(--bg); cursor: col-resize; touch-action: none; }
  .divider:hover, .divider:focus-visible { background: var(--accent); }
</style>
