<script lang="ts">
  let { label, text }: { label: string; text: string } = $props();
  const id = $props.id();
  let trigger: HTMLButtonElement;
  let tip: HTMLSpanElement;
  let open = $state(false);

  function show() {
    if (open || !tip.showPopover) return;
    tip.showPopover();
    open = true;
    const rect = trigger.getBoundingClientRect();
    const left = Math.min(rect.left, window.innerWidth - tip.offsetWidth - 8);
    const above = rect.top - tip.offsetHeight;
    tip.style.left = Math.max(8, left) + "px";
    tip.style.top = (above >= 8 ? above : rect.bottom) + "px";
  }

  function hide() {
    if (open) tip.hidePopover();
    open = false;
  }

  $effect(() => {
    if (!open) return;
    window.addEventListener("scroll", hide, true);
    window.addEventListener("resize", hide);
    return () => {
      window.removeEventListener("scroll", hide, true);
      window.removeEventListener("resize", hide);
    };
  });
</script>

<span class="help" role="presentation" onpointerleave={(e) => { if (e.pointerType === "mouse" && !trigger.matches(":focus-visible")) hide(); }}>
  <button type="button" class="ghost" bind:this={trigger} aria-label={`Help for ${label}`} aria-describedby={id}
    title={typeof HTMLElement !== "undefined" && !("showPopover" in HTMLElement.prototype) ? text : undefined}
    onpointerenter={(e) => { if (e.pointerType === "mouse") show(); }}
    onfocus={show} onblur={hide} onclick={show}>
    <svg aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor">
      <circle cx="8" cy="8" r="6.5" />
      <path d="M8 7.5v3.4M8 5v.1" stroke-width="1.5" stroke-linecap="round" />
    </svg>
  </button>
  <span bind:this={tip} {id} role="tooltip" popover="auto" ontoggle={() => open = tip.matches(":popover-open")}>{text}</span>
</span>

<style>
  .help { display: inline-flex; }
  button.ghost { border: 0; padding: 3px; color: var(--dim); }
  button:hover, button:focus-visible { color: var(--accent); }
  [role="tooltip"] {
    position: fixed; inset: auto; margin: 0; padding: 8px 10px; box-sizing: border-box;
    width: max-content; max-width: min(310px, 100vw - 16px);
    background: var(--raised); border: 1px solid var(--line); border-radius: 6px;
    color: var(--text); font-size: 12px; font-weight: 400; line-height: 1.5;
    box-shadow: 0 4px 14px #0003;
  }
  @supports not selector(:popover-open) { [role="tooltip"] { display: none; } }
</style>
