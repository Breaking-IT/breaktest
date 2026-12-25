<script lang="ts">
  // A drop-down list in the style of a desktop app's pop-up button, in place of the browser's
  // <select>. The button shows the current value; the list opens in the top layer (a popover),
  // so a dialog or a scrolling pane never clips it, and flips upward when there is no room below.
  //
  // `value` is either bound (`bind:value`) or controlled: with `onchange` the component only
  // reports the choice and shows whatever `value` the parent passes back, which suits lists
  // that act instead of keep a value ("Add a check…").
  import { tick } from "svelte";
  import { filterOptions, moveIndex, typeahead, TypeBuffer, placeList, type DropdownOption } from "./dropdown";

  let {
    options,
    value = $bindable(""),
    onchange,
    onopen,
    searchable = false,
    unset = false,
    placeholder = "",
    disabled = false,
    title,
    id,
    class: className = "",
    "aria-label": ariaLabel,
  }: {
    options: DropdownOption[];
    value?: string;
    onopen?: () => void;
    searchable?: boolean;
    onchange?: (value: string) => void;
    /** The value shown is only the default: it is shown grey, as nothing is set. */
    unset?: boolean;
    /** Shown when no option has the value. */
    placeholder?: string;
    disabled?: boolean;
    title?: string;
    id?: string;
    class?: string;
    "aria-label"?: string;
  } = $props();

  const uid = `dd-${Math.random().toString(36).slice(2, 10)}`;
  const popover = typeof HTMLElement !== "undefined" && "showPopover" in HTMLElement.prototype;
  let open = $state(false);
  let active = $state(-1);
  let button = $state<HTMLButtonElement | HTMLInputElement>();
  let query = $state("");
  const visible = $derived(searchable ? filterOptions(options, query) : options);
  let highlighted = $state<string>();
  const searchIndex = $derived(visible.findIndex(o => o.value === highlighted && !o.disabled));
  const cursor = $derived(searchable ? (searchIndex >= 0 ? searchIndex : moveIndex(visible, -1, "ArrowDown")) : active);
  let list = $state<HTMLDivElement>();
  const index = $derived(options.findIndex((o) => o.value === value));
  const current = $derived(index >= 0 ? options[index] : null);
  const buffer = new TypeBuffer();

  function show() {
    if (disabled || open || !options.length) return;
    active = index >= 0 && !options[index].disabled ? index : moveIndex(options, -1, "ArrowDown");
    highlighted = value;
    open = true;
    onopen?.();
  }
  function close(focus = true) {
    if (!open) return;
    open = false;
    query = "";
    buffer.clear();
    if (focus) button?.focus();
  }
  function choose(i: number, focus = true) {
    const option = visible[i];
    if (!option || option.disabled) return;
    close(focus);
    if (option.value === value && !onchange) return;
    if (onchange) { if (option.value !== value) onchange(option.value); }
    else value = option.value;
  }
  function scrollActive() {
    list?.querySelector<HTMLElement>(`[data-index="${cursor}"]`)?.scrollIntoView({ block: "nearest" });
  }
  function position() {
    if (!list || !button) return;
    const anchor = button.getBoundingClientRect();
    list.style.maxHeight = "none";
    list.style.minWidth = `${anchor.width}px`;
    const place = placeList(anchor, list.scrollHeight + 2, list.offsetWidth, { width: innerWidth, height: innerHeight });
    Object.assign(list.style, { top: `${place.top}px`, left: `${place.left}px`, maxHeight: `${place.maxHeight}px`, minWidth: `${place.minWidth}px` });
    list.classList.toggle("up", place.up);
  }
  /** Puts the list in the top layer, places it, and keeps it with its button. */
  function layer(node: HTMLDivElement) {
    const trigger = button;
    if (!trigger) return;
    if (popover) { try { node.showPopover(); } catch { /* already shown */ } }
    position();
    scrollActive();
    const outside = (event: PointerEvent) => { const target = event.target as Node; if (!node.contains(target) && !trigger.contains(target)) close(false); };
    const scrolled = (event: Event) => {
      if (event.target instanceof Node && node.contains(event.target)) return;
      const r = trigger.getBoundingClientRect();
      if (r.bottom < 0 || r.top > innerHeight) close(false); else position();
    };
    const resized = () => close(false);
    addEventListener("pointerdown", outside, true);
    addEventListener("scroll", scrolled, true);
    addEventListener("resize", resized);
    return { destroy() { removeEventListener("pointerdown", outside, true); removeEventListener("scroll", scrolled, true); removeEventListener("resize", resized); } };
  }

  $effect(() => {
    if (searchable && open) {
      void visible;
      position();
      scrollActive();
    }
  });

  function keydown(event: KeyboardEvent) {
    if (disabled) return;
    const key = event.key;
    if (searchable) {
      if (event.isComposing) return;
      if (key === "Escape" && open) { event.preventDefault(); event.stopPropagation(); close(); }
      else if (key === "Enter") {
        event.preventDefault();
        if (!open) show(); else if (cursor >= 0) choose(cursor);
      } else if (["ArrowDown", "ArrowUp", "PageDown", "PageUp"].includes(key)) {
        event.preventDefault();
        if (!open) show();
        else highlighted = visible[moveIndex(visible, cursor, key)]?.value;
        void tick().then(scrollActive);
      }
      return;
    }
    const printable = key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey;
    const typing = key === " " && buffer.active();
    if (!open) {
      if (["ArrowDown", "ArrowUp", "Enter"].includes(key) || (key === " " && !typing)) { event.preventDefault(); show(); return; }
      if (printable) {
        // Typing on a closed list picks the option, as a native pop-up button does.
        event.preventDefault();
        const found = typeahead(options, index, buffer.add(key));
        if (found >= 0 && found !== index) choose(found);
      }
      return;
    }
    if (key === "Escape") { event.preventDefault(); event.stopPropagation(); close(); return; }
    if (key === "Enter" || (key === " " && !typing)) { event.preventDefault(); if (active >= 0) choose(active); else close(); return; }
    if (key === "Tab") { if (active >= 0) choose(active, false); else close(false); return; }
    if (["ArrowDown", "ArrowUp", "Home", "End", "PageDown", "PageUp"].includes(key)) {
      event.preventDefault();
      active = moveIndex(options, active, key);
      scrollActive();
      return;
    }
    if (printable) {
      event.preventDefault();
      const found = typeahead(options, active, buffer.add(key));
      if (found >= 0) { active = found; scrollActive(); }
    }
  }
</script>

<!-- The list is in the button's place in the document (shown in the top layer): inside a
     <label>, a click on it would activate the label, which clicks the button and opens the list
     again. The list's click handler cancels that (preventDefault: no label activation). -->
{#if searchable}
  <span class="search-picker {className}">
    <input
      bind:this={button} type="text" {id} {title} {disabled}
      class="dropdown" class:open class:unset={unset && !open}
      role="combobox" aria-label={ariaLabel} aria-autocomplete="list" aria-expanded={open}
      aria-controls="{uid}-list" aria-activedescendant={open && cursor >= 0 ? `${uid}-${cursor}` : undefined}
      autocomplete="off" spellcheck="false"
      value={open ? query : current?.label ?? placeholder}
      placeholder={open ? "Search models…" : placeholder}
      onbeforeinput={(event) => { if (!open) event.currentTarget.select(); }}
      onclick={show} onkeydown={keydown} onblur={() => close(false)}
      oninput={(event) => {
        show();
        query = event.currentTarget.value;
        highlighted = undefined;
      }}
    />
    <svg class="chevron" viewBox="0 0 10 14" aria-hidden="true"><path d="M2 5.2 5 2.2l3 3M2 8.8l3 3 3-3" /></svg>
  </span>
{:else}
<button
  bind:this={button}
  type="button"
  {id}
  {title}
  {disabled}
  class="dropdown {className}"
  class:open
  class:unset={unset || !current}
  role="combobox"
  aria-label={ariaLabel}
  aria-haspopup="listbox"
  aria-expanded={open}
  aria-controls="{uid}-list"
  aria-activedescendant={open && active >= 0 ? `${uid}-${active}` : undefined}
  onclick={() => (open ? close() : show())}
  onkeydown={keydown}
  onblur={() => close(false)}
>
  <span class="face">
    <span class="value">{current?.label ?? placeholder}</span>
    <!-- Every label, invisible, so the button is as wide as its longest option, as a native one is. -->
    {#each options as option}<span class="sizer" aria-hidden="true">{option.label}</span>{/each}
    {#if placeholder}<span class="sizer" aria-hidden="true">{placeholder}</span>{/if}
  </span>
  <svg class="chevron" viewBox="0 0 10 14" aria-hidden="true"><path d="M2 5.2 5 2.2l3 3M2 8.8l3 3 3-3" /></svg>
</button>
{/if}

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events (the keyboard stays on the button) -->
  <div
    bind:this={list}
    use:layer
    popover={popover ? "manual" : undefined}
    class="dropdown-list"
    class:fallback={!popover}
    id="{uid}-list"
    role="listbox"
    tabindex="-1"
    aria-label={ariaLabel}
    onmousedown={(event) => event.preventDefault()}
    onclick={(event) => event.preventDefault()}
  >
    {#each visible as option, i}
      {#if option.group && option.group !== visible[i - 1]?.group}<div class="group" role="presentation">{option.group}</div>{/if}
      <div
        id="{uid}-{i}"
        data-index={i}
        class="option"
        class:active={i === cursor}
        class:disabled={option.disabled}
        role="option"
        tabindex="-1"
        aria-selected={option.value === value}
        aria-disabled={option.disabled || undefined}
        title={option.title}
        onmousemove={() => { if (!option.disabled) { if (searchable) highlighted = option.value; else active = i; } }}
        onclick={() => choose(i)}
        onkeydown={() => {}}
      >
        <span class="check">{#if option.value === value}<svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.2 6.4 4.8 9 9.8 3.2" /></svg>{/if}</span>
        <span class="label">{option.label}</span>
        {#if option.hint}<span class="hint">{option.hint}</span>{/if}
      </div>
    {:else}
      <div class="empty" role="option" aria-selected="false" aria-disabled="true">No matching models</div>
    {/each}
  </div>
{/if}

<style>
  .search-picker { position: relative; min-width: 0; }
  .search-picker input { width: 100%; box-sizing: border-box; padding-right: 22px; text-overflow: ellipsis; }
  .search-picker .chevron { position: absolute; right: 7px; top: 50%; transform: translateY(-50%); pointer-events: none; }
  .search-picker .unset, .empty { color: var(--dim); }
  .empty { padding: 4px 8px; }
  .dropdown {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    /* In a crowded row it keeps its width, as a native pop-up button does. */
    flex-shrink: 0;
    max-width: 100%;
    min-width: 0;
    padding: 5px 7px 5px 8px;
    color: var(--text);
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 6px;
    text-align: left;
    cursor: default;
    vertical-align: middle;
  }
  .dropdown.open { border-color: var(--accent); }
  .dropdown.unset .value { color: var(--dim); }
  .face { display: grid; min-width: 0; flex: 1; overflow: hidden; }
  .value, .sizer { grid-area: 1 / 1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .sizer { visibility: hidden; height: 0; }
  .chevron { flex: none; width: 8px; height: 12px; fill: none; stroke: var(--dim); stroke-width: 1.5; stroke-linecap: round; stroke-linejoin: round; }
  .dropdown:hover:not(:disabled) .chevron, .dropdown.open .chevron { stroke: var(--text); }

  .dropdown-list {
    position: fixed;
    inset: auto;
    margin: 0;
    z-index: 1000;
    width: max-content;
    max-width: calc(100vw - 12px);
    padding: 4px;
    overflow-y: auto;
    overscroll-behavior: contain;
    color: var(--text);
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    box-shadow: 0 10px 32px #0008, 0 1px 3px #0004;
    font: inherit;
    font-size: 13px;
    outline: none;
    -webkit-user-select: none;
    user-select: none;
  }
  .dropdown-list::backdrop { display: none; }
  .group { padding: 7px 12px 3px 6px; color: var(--dim); font-size: 11px; font-weight: 600; }
  .option {
    display: grid;
    grid-template-columns: 14px minmax(0, 1fr) auto;
    align-items: center;
    gap: 6px;
    padding: 4px 12px 4px 6px;
    border-radius: 5px;
    white-space: nowrap;
    line-height: 18px;
  }
  .option.active { background: var(--accent); color: var(--accent-text); }
  .option.disabled { opacity: 0.4; }
  .check svg { display: block; width: 12px; height: 12px; fill: none; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; stroke-linejoin: round; }
  .label { overflow: hidden; text-overflow: ellipsis; }
  .hint { margin-left: 16px; color: var(--dim); font-size: 11px; }
  .option.active .hint { color: inherit; opacity: 0.8; }
</style>
