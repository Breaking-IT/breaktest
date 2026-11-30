<script lang="ts">
  // The frame of the validation window while it floats over the Studio window: most of the
  // window at first, moved by its toolbar, resized by its corner. It does not block the rest
  // of the Studio. Escape hides it; a run goes on, and opening it again shows it.
  import { onMount, type Snippet } from "svelte";

  let { onClose, onFocus, children }: { onClose: () => void; /** The keyboard came into the panel from the rest of the window. */ onFocus?: () => void; children: Snippet } = $props();

  let frame = $state<HTMLDivElement>();
  // Moved by hand: where its corner is. Until then it sits in the middle with a margin around.
  let place = $state<{ x: number; y: number } | null>(null);

  onMount(() => {
    // The keyboard goes to the panel, and back to where it was when the panel closes.
    const before = document.activeElement as HTMLElement | null;
    frame?.focus();
    return () => { if (before?.isConnected) before.focus(); };
  });

  function move(event: PointerEvent) {
    const target = event.target as HTMLElement;
    if (event.button !== 0 || !frame || !target.closest("[data-drag-handle]") || target.closest("button, input, label, select, .dropdown, [role=listbox], a")) return;
    event.preventDefault();
    frame.focus();
    const box = frame.getBoundingClientRect();
    const startX = event.clientX, startY = event.clientY;
    const handle = frame;
    handle.setPointerCapture(event.pointerId);
    const update = (e: PointerEvent) => {
      place = {
        x: Math.max(80 - box.width, Math.min(window.innerWidth - 80, box.left + e.clientX - startX)),
        y: Math.max(0, Math.min(window.innerHeight - 40, box.top + e.clientY - startY)),
      };
    };
    const finish = () => { handle.removeEventListener("pointermove", update); handle.removeEventListener("pointerup", finish); handle.removeEventListener("pointercancel", finish); handle.removeEventListener("lostpointercapture", finish); };
    handle.addEventListener("pointermove", update);
    handle.addEventListener("pointerup", finish);
    handle.addEventListener("pointercancel", finish);
    handle.addEventListener("lostpointercapture", finish);
  }
  function focusin(event: FocusEvent) {
    if (!frame?.contains(event.relatedTarget as Node | null)) onFocus?.();
  }
  function key(event: KeyboardEvent) {
    if (event.key !== "Escape" || event.defaultPrevented) return;
    event.stopPropagation();
    onClose();
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="validation-panel" class:placed={place !== null} role="dialog" aria-label="Validation" tabindex="-1" bind:this={frame} style:left={place ? `${place.x}px` : undefined} style:top={place ? `${place.y}px` : undefined} onpointerdown={move} onkeydown={key} onfocusin={focusin}>
  {@render children()}
</div>

<style>
  .validation-panel {
    position: fixed;
    left: 4vw;
    top: 6vh;
    width: 92vw;
    height: 88vh;
    min-width: 520px;
    min-height: 260px;
    max-width: 100vw;
    max-height: 100vh;
    z-index: 8;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    resize: both;
    background: var(--panel);
    border: 1px solid var(--accent);
    border-radius: 10px;
    box-shadow: 0 18px 60px #0008;
    outline: none;
  }
  .validation-panel > :global(*) { flex: 1; min-height: 0; }
  .validation-panel :global([data-drag-handle]) { cursor: move; touch-action: none; }
  .validation-panel :global([data-drag-handle] button), .validation-panel :global([data-drag-handle] label), .validation-panel :global([data-drag-handle] .dropdown) { cursor: pointer; }
</style>
