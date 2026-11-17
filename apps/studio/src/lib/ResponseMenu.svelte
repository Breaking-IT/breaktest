<script lang="ts">
  // The menu for text selected in a response: copy it, or turn it into an assertion or an
  // extractor of the request. An extractor asks for its variable's name first.
  import { assertionFor, jsonPathExtractor, noContainsReason, regexExtractor, type RequestAddition, type ResponseActions, type ResponseSelection } from "./response-actions";

  let { x, y, selection, text, actions, onClose, why }: {
    x: number; y: number;
    /** What the selection is; null when nothing but copying fits (`why` says so). */
    selection: ResponseSelection | { part: "headerName"; name: string } | null;
    why?: string;
    /** The selected text as shown. */
    text: string;
    actions: ResponseActions;
    onClose: () => void;
  } = $props();

  type Draft = { kind: "regex" | "jsonpath"; expression: string; name: string; note: string; from?: string };
  let mode = $state<"menu" | "draft" | "done">("menu");
  let draft = $state<Draft | null>(null);
  let result = $state<{ ok: boolean; message: string; tab: "Assertions" | "Extractors" } | null>(null);
  let busy = $state(false);
  let box = $state<HTMLDivElement>();
  let nameInput = $state<HTMLInputElement>();

  const assertion = $derived(selection ? assertionFor(selection, text, actions.typescript) : null);
  const noContains = $derived(assertion || !selection ? null : noContainsReason(selection, text));
  const regex = $derived(!selection || selection.part === "headerName" ? null : regexExtractor(selection));
  const jsonpath = $derived(!selection || selection.part === "headerName" ? null : jsonPathExtractor(selection));
  /** The builders take any selection that proposes something. */
  const canBuild = $derived(!!selection && !!actions.pick && (!!assertion || !!regex || !!jsonpath || selection.part === "headerName" || selection.part === "status"));
  function build(tab: "Assertions" | "Extractors") { if (selection && actions.pick) actions.pick({ selection, text }, tab); onClose(); }
  const validName = $derived(!!draft && /^[A-Za-z_][A-Za-z0-9_]*$/.test(draft.name));

  // Kept inside the window.
  const left = $derived(Math.max(8, Math.min(x, (typeof window === "undefined" ? 1200 : window.innerWidth) - 380)));
  const top = $derived(Math.max(8, Math.min(y, (typeof window === "undefined" ? 800 : window.innerHeight) - (mode === "draft" ? 230 : 160))));

  $effect(() => {
    const away = (event: PointerEvent) => { if (box && !box.contains(event.target as Node)) onClose(); };
    const key = (event: KeyboardEvent) => { if (event.key === "Escape") { event.stopPropagation(); event.preventDefault(); onClose(); } };
    window.addEventListener("pointerdown", away, true);
    window.addEventListener("keydown", key, true);
    return () => { window.removeEventListener("pointerdown", away, true); window.removeEventListener("keydown", key, true); };
  });
  $effect(() => { if (mode === "draft" && nameInput) { nameInput.focus(); nameInput.select(); } });
  $effect(() => { if (mode === "menu") box?.querySelector<HTMLButtonElement>("button")?.focus(); });
  // A confirmation goes away by itself.
  $effect(() => { if (mode === "done") { const timer = setTimeout(onClose, 8000); return () => clearTimeout(timer); } });

  async function run(addition: RequestAddition, tab: "Assertions" | "Extractors") {
    busy = true;
    try { const done = await actions.add(addition); result = { ...done, tab }; }
    catch (error) { result = { ok: false, message: String(error), tab }; }
    busy = false;
    mode = "done";
  }
  function copy() { void navigator.clipboard?.writeText(text).catch(() => {}); onClose(); }
  function startRegex() {
    if (!regex) return;
    draft = { kind: "regex", expression: regex.value.regex as string, name: regex.name, note: regex.note, from: regex.value.from as string | undefined };
    mode = "draft";
  }
  function startJsonPath() {
    if (!jsonpath) return;
    draft = { kind: "jsonpath", expression: jsonpath.path, name: jsonpath.name, note: "" };
    mode = "draft";
  }
  function addDraft() {
    if (!draft || !validName || busy) return;
    const value: Record<string, unknown> = draft.kind === "regex" ? { ...(draft.from ? { from: draft.from } : {}), regex: draft.expression } : { jsonpath: draft.expression };
    void run({ kind: "extract", name: draft.name, value, label: "" }, "Extractors");
  }
  function menuKeys(event: KeyboardEvent) {
    if (!["ArrowDown", "ArrowUp"].includes(event.key)) return;
    event.preventDefault();
    const items = [...(box?.querySelectorAll<HTMLButtonElement>("[role=menuitem]") ?? [])];
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    items[(at + (event.key === "ArrowDown" ? 1 : items.length - 1)) % items.length]?.focus();
  }
</script>

<div class="response-menu" bind:this={box} style:left={`${left}px`} style:top={`${top}px`} role="presentation" oncontextmenu={(event) => event.preventDefault()}>
  {#if mode === "menu"}
    <div role="menu" tabindex="-1" aria-label="Selected text" onkeydown={menuKeys}>
      <button role="menuitem" onclick={copy}>Copy</button>
      {#if canBuild}<button role="menuitem" onclick={() => build("Assertions")}>Build an assertion from this…</button><button role="menuitem" onclick={() => build("Extractors")}>Build an extractor from this…</button>{/if}
      {#if assertion}<button role="menuitem" onclick={() => run(assertion, "Assertions")} disabled={busy}>{assertion.label}</button>
      {:else if noContains}<button role="menuitem" disabled aria-describedby="no-contains" title={noContains}>Add assertion: contains…</button><p class="hint" id="no-contains">{noContains}</p>{/if}
      {#if regex}<button role="menuitem" onclick={startRegex}>Add regex extractor…</button>{/if}
      {#if jsonpath}<button role="menuitem" onclick={startJsonPath}>Add JSONPath extractor <span class="mono dim">{jsonpath.path}</span>…</button>{/if}
      {#if why}<p class="hint">{why}</p>{/if}
    </div>
  {:else if mode === "draft" && draft}
    <form class="draft" onsubmit={(event) => { event.preventDefault(); addDraft(); }}>
      <strong>{draft.kind === "regex" ? `Regex extractor${draft.from === "headers" ? " on the headers" : ""}` : "JSONPath extractor"}</strong>
      <label><span>{draft.kind === "regex" ? "Regex" : "JSONPath"}</span><input class="mono" bind:value={draft.expression} spellcheck="false" aria-label={draft.kind === "regex" ? "Regular expression" : "JSONPath"} /></label>
      {#if draft.note}<p class="note">{draft.note}</p>{/if}
      <label><span>Variable</span><input class="mono" bind:this={nameInput} bind:value={draft.name} spellcheck="false" aria-label="Variable name" aria-invalid={!validName} /></label>
      {#if !validName}<p class="bad">Letters, digits and _, not starting with a digit.</p>{/if}
      <div class="buttons"><button type="button" class="ghost" onclick={onClose}>Cancel</button><button type="submit" class="primary" disabled={!validName || busy || !draft.expression}>Add extractor</button></div>
    </form>
  {:else if mode === "done" && result}
    <div class="done" role="status">
      <span class={result.ok ? "ok" : "bad"}>{result.ok ? "✓" : "✕"}</span>
      <span>{result.message}</span>
      {#if result.ok && actions.show}<button class="ghost" onclick={() => { actions.show?.(result!.tab); onClose(); }}>Show {result.tab}</button>{/if}
    </div>
  {/if}
</div>

<style>
  .response-menu { position: fixed; z-index: 1000; min-width: 220px; max-width: 380px; padding: 4px; background: var(--raised); border: 1px solid var(--line); border-radius: 8px; box-shadow: 0 10px 30px rgb(0 0 0 / 0.35); font-size: 12px; user-select: none; -webkit-user-select: none; }
  [role=menu] { display: flex; flex-direction: column; outline: none; }
  [role=menuitem] { display: block; width: 100%; text-align: left; border: 0; border-radius: 5px; background: transparent; padding: 5px 10px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-size: 12px; }
  [role=menuitem]:hover, [role=menuitem]:focus-visible { background: var(--select); outline: none; }
  .draft { display: flex; flex-direction: column; gap: 6px; padding: 6px 8px; user-select: text; -webkit-user-select: text; }
  .draft label { display: grid; grid-template-columns: 64px minmax(0, 1fr); align-items: center; gap: 8px; }
  .draft label span { color: var(--dim); }
  .draft input { width: 100%; font-size: 12px; }
  .buttons { display: flex; justify-content: flex-end; gap: 6px; margin-top: 2px; }
  .note { margin: 0; padding: 4px 8px; border-radius: 5px; background: color-mix(in srgb, var(--warn) 12%, transparent); }
  .done { display: flex; align-items: center; gap: 8px; padding: 4px 8px; }
  .done button { margin-left: auto; font-size: 12px; white-space: nowrap; }
  [role=menuitem]:disabled { color: var(--dim); cursor: default; }
  .hint { margin: 0 10px 4px; color: var(--dim); font-size: 11px; white-space: normal; }
  .mono { font-family: var(--mono); }
  .dim { color: var(--dim); }
  .ok { color: var(--ok); }
  .bad { color: var(--bad); margin: 0; }
</style>
