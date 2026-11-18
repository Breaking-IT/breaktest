<script lang="ts">
  // Code-mode: the project's files as text. TypeScript files get the language service (completion,
  // hover, type errors); every file shows the engine's own checks in place.
  import { onMount } from "svelte";
  import { EditorView, basicSetup } from "codemirror";
  import { EditorState, Compartment, Prec, Annotation } from "@codemirror/state";
  import { textChange } from "./text-change";
  import { timed } from "./perf";
  import { keymap, runScopeHandlers } from "@codemirror/view";
  import { completionStatus, hasNextSnippetField, hasPrevSnippetField } from "@codemirror/autocomplete";
  import { indentUnit } from "@codemirror/language";
  import { SearchQuery, search, setSearchQuery, findNext, findPrevious, replaceNext, replaceAll } from "@codemirror/search";
  import { typescriptEditing, nameOf, type EditorProject } from "./ts-editor";
  import { tsClient } from "./ts-client";
  import type { Problem } from "./ts-service";
  import { javascript } from "@codemirror/lang-javascript";
  import { isTypeScript } from "./typescript-plan";
  import { setDiagnostics, type Diagnostic as Mark } from "@codemirror/lint";
  import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
  import { tags } from "@lezer/highlight";
  import type { Diagnostic } from "./backend";
  import { undo as undoCommand, redo as redoCommand, isolateHistory } from "@codemirror/commands";
  import { Transaction } from "@codemirror/state";
  import { showRequestIds } from "./id-display";
  import { tabIndent } from "./tab-indent";
  import { switchFile } from "./editor-files";

  // `project` (optional) lets the language service see the other files of a project.
  // `file` names the document: each file keeps its own editor state and undo history.
  let { text, diagnostics, onChange, onPointerEdit, project, file = "" }: { text: string; diagnostics: Diagnostic[]; onChange: (text: string) => void; onPointerEdit?:()=>void; project?: EditorProject; file?: string } = $props();

  let host: HTMLDivElement;
  let view: EditorView | undefined;
  // A local edit already sent this exact string to the parent. Avoid flattening the
  // entire CodeMirror document again when the parent echoes it back.
  let lastPublished: { doc: EditorState["doc"]; text: string } | undefined;
  let scrolledFromExplorer = false;
  const readOnly = new Compartment();
  /** Escape ends a completion snippet or closes the completion list and nothing more. Without
   * this, CodeMirror takes any Escape as "leave the editor": for two seconds Tab then moves the
   * focus out instead of to the next field or indenting. */
  function escapeStaysInEditor(event: KeyboardEvent, editor: EditorView) {
    if (event.key !== "Escape") return;
    const state = editor.state;
    if (!hasNextSnippetField(state) && !hasPrevSnippetField(state) && completionStatus(state) === null) return;
    // CodeMirror arms its Tab-leaves-the-editor mode after the handlers of this key ran.
    queueMicrotask(() => { editor.setTabFocusMode(false); if (!editor.hasFocus) editor.focus(); });
  }

  /** Marks a change of the text made from outside the editor. */
  const external = Annotation.define<boolean>();
  let idsShown = $state(localStorage.getItem("bt-show-request-ids") === "1");
  const idPreference = new Compartment();
  function toggleIds() {
    idsShown = !idsShown;
    localStorage.setItem("bt-show-request-ids", idsShown ? "1" : "0");
    view?.dispatch({ effects: idPreference.reconfigure(showRequestIds.of(idsShown)) });
  }
  const language = new Compartment();
  // TypeScript and JavaScript files complete, hover and type-check through the language service
  // (ts-editor.ts); other files (CSV, JSON, text) are plain text.
  const assist = new Compartment();
  const assistFor = () => isTypeScript(file) ? typescriptEditing(tsClient(), { name: () => nameOf(file, project), project: () => project, problems: showTypeProblems }) : [];
  const syntaxFor = () => isTypeScript(file) ? [javascript({ typescript: true })] : [];


  const theme = EditorView.theme({
    "&": { height: "100%", fontSize: "13px", backgroundColor: "var(--panel)", color: "var(--text)" },
    ".cm-scroller": { fontFamily: "var(--mono)", lineHeight: "1.55" },
    ".cm-gutters": { backgroundColor: "var(--panel)", color: "var(--dim)", border: "none" },
    ".cm-activeLine, .cm-activeLineGutter": { backgroundColor: "color-mix(in srgb, var(--select) 45%, transparent)" },
    "&.cm-focused": { outline: "none" },
    ".cm-cursor": { borderLeftColor: "var(--accent)" },
    "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": { backgroundColor: "var(--select)" },
    ".cm-tooltip": { backgroundColor: "var(--raised)", border: "1px solid var(--line)", color: "var(--text)", borderRadius: "6px" },
    ".cm-foldPlaceholder": { backgroundColor: "var(--select)", color: "var(--accent)", border: "1px solid var(--line)", fontFamily: "var(--mono)", padding: "0 6px", marginLeft: "6px", cursor: "pointer" },
    ".cm-search": { display: "grid", gridTemplateColumns: "minmax(140px, 1fr) repeat(6, auto)", alignItems: "center", gap: "8px", padding: "12px 36px 12px 12px !important", fontFamily: "var(--sans)", borderTop: "1px solid var(--line)" },
    ".cm-search .cm-textfield": { background: "var(--panel)", color: "var(--text)", border: "1px solid var(--line)", borderRadius: "6px", padding: "7px 9px", fontSize: "12px", minWidth: "180px", outline: "none" },
    ".cm-search .cm-textfield:focus": { borderColor: "var(--accent)", boxShadow: "0 0 0 2px color-mix(in srgb, var(--accent) 20%, transparent)" },
    ".cm-search .cm-button": { background: "var(--panel)", color: "var(--text)", border: "1px solid var(--line)", borderRadius: "6px", padding: "6px 10px", fontSize: "12px", textTransform: "capitalize", cursor: "pointer" },
    ".cm-search .cm-button:hover": { background: "var(--select)" },
    ".cm-search .cm-button:disabled": { opacity: "0.4", cursor: "default" },
    ".cm-search label": { display: "inline-flex", alignItems: "center", gap: "5px", fontSize: "12px", color: "var(--dim)" },
    ".cm-search input[type=checkbox]": { accentColor: "var(--accent)" },
    ".cm-search input[name=replace]": { gridColumn: "1", gridRow: "2" },
    ".cm-search button[name=replace]": { gridColumn: "2 / span 2", gridRow: "2" },
    ".cm-search button[name=replaceAll]": { gridColumn: "4 / span 2", gridRow: "2" },
    ".cm-search br": { display: "none" },
    ".cm-search button[name=close]": { color: "var(--dim)", padding: "6px", fontSize: "18px", top: "5px", right: "6px" },
    ".cm-panels": { backgroundColor: "var(--raised)", color: "var(--text)" },
  });

  const colours = HighlightStyle.define([
    { tag: tags.comment, color: "var(--dim)", fontStyle: "italic" },
    { tag: [tags.propertyName, tags.definition(tags.propertyName)], color: "var(--accent)" },
    { tag: [tags.string, tags.special(tags.string)], color: "var(--ok)" },
    { tag: [tags.number, tags.bool, tags.null], color: "var(--warn)" },
    { tag: tags.keyword, color: "var(--warn)" },
  ]);

  onMount(() => {
    view = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: text,
        extensions: [
          basicSetup, search(),
          Prec.highest(keymap.of([{key:"Mod-f",run:()=>{find();return true;}}])),
          language.of(syntaxFor()),
          assist.of(assistFor()),
          indentUnit.of("  "), idPreference.of(showRequestIds.of(idsShown)),
          Prec.lowest(keymap.of([tabIndent])),
          theme,
          syntaxHighlighting(colours),
          readOnly.of(EditorState.readOnly.of(false)),
          // The app's own shortcuts win over the editor's for these keys.
          keymap.of([{ key: "Mod-Enter", run: () => true }]),
          Prec.highest(EditorView.domEventHandlers({ mousedown(event, editor) {
            onPointerEdit?.();
            const placeCaret = scrolledFromExplorer && event.button === 0 && !event.shiftKey && !event.metaKey && !event.ctrlKey && !event.altKey;
            scrolledFromExplorer = false;
            if (placeCaret) {
              const pos = editor.posAtCoords({x:event.clientX,y:event.clientY});
              if (pos !== null) { editor.dispatch({selection:{anchor:pos}}); editor.focus(); }
            }
            return false; // CodeMirror still handles drag, double-click and modifier selection.
          }, keydown: (event, editor) => { escapeStaysInEditor(event, editor); return false; } })),
          EditorView.updateListener.of((update) => {
            if (!update.docChanged) return;
            // The marks kept for the next combined list move with the text, as the shown ones do.
            const move = (m: Mark): Mark => ({ ...m, from: update.changes.mapPos(m.from), to: update.changes.mapPos(m.to, -1) });
            checkedMarks = checkedMarks.map(move);
            typeMarks = typeMarks.map(move);
            const doc = update.state.doc.toString();
            // Text set from outside is the app's already.
            if (!update.transactions.some((tr) => tr.annotation(external))) {
              lastPublished = { doc: update.state.doc, text: doc };
              onChange(doc);
            }
          }),
        ],
      }),
    });
    shownFile = file;
    // New files start from a state without the per-language assistance; opening a file sets it.
    blank = view.state.update({ effects: assist.reconfigure([]) }).state;
    return () => { view?.destroy(); };
  });

  /** The states of the files that are not in the editor, by file; a file seen for the first
   * time starts from the first state (its settings), without its history. */
  const states = new Map<string, EditorState>();
  let shownFile = "";
  let blank: EditorState | undefined;
  /** Whether the next change from outside is an undo step of its own (an explorer edit). */
  let isolateNext = false;
  const fresh = (doc: string) => blank!.update({ changes: { from: 0, to: blank!.doc.length, insert: doc }, annotations: Transaction.addToHistory.of(false) }).state;

  // Text changed from outside (UI-mode edit, file opened): replace only the part that differs,
  // so the cursor, folds and the syntax tree outside it stay as they are.
  $effect(() => {
    if (!view) return;
    const target = file;
    if (target !== shownFile) {
      // Another file: its own state and history come back, with what changed in it meanwhile.
      const next = switchFile(states, shownFile, view.state, target, text, fresh);
      shownFile = target;
      view.setState(next.state);
      typeMarks = [];
      view.dispatch({ effects: [idPreference.reconfigure(showRequestIds.of(idsShown)), language.reconfigure(syntaxFor()), assist.reconfigure(assistFor())] });
      if (next.change) view.dispatch({ changes: next.change, annotations: external.of(true) });
      return;
    }
    if (lastPublished?.doc === view.state.doc && lastPublished.text === text) return;
    const current = view.state.doc.toString();
    if (text === current) return;
    const change = textChange(current, text);
    const annotations = isolateNext ? [external.of(true), isolateHistory.of("full")] : [external.of(true)];
    isolateNext = false;
    timed("editor-update", () => view!.dispatch({ changes: change, annotations }));
  });

  // Two sources of marks share the editor's diagnostics: the app's checks (`diagnostics`, from the
  // last check of the saved plan) and the language service's type errors (TypeScript files). Each
  // keeps its latest list; every change of either puts the combined list in.
  let checkedMarks: Mark[] = [];
  let typeMarks: Mark[] = [];
  function showMarks() {
    if (!view) return;
    view.dispatch(setDiagnostics(view.state, [...checkedMarks, ...typeMarks]));
  }
  /** Type diagnostics for the text the editor has now (the plugin drops older answers). */
  function showTypeProblems(found: Problem[]) {
    if (!view) return;
    const doc = view.state.doc;
    const taken = new Set(checkedMarks.map((m) => `${doc.lineAt(Math.min(m.from, doc.length)).number}`));
    const messages = new Set(checkedMarks.map((m) => m.message));
    typeMarks = found
      // A syntax error is the app's own check as well: shown once, by whichever has it on that line.
      .filter((p) => !(p.syntax && (taken.has(`${doc.lineAt(Math.min(p.from, doc.length)).number}`) || messages.has(p.message))))
      .map((p) => {
        const from = Math.min(p.from, doc.length), to = Math.min(Math.max(p.to, from + 1), doc.length);
        return { from, to: Math.max(to, from), severity: p.severity, message: p.message, source: `ts${p.code}` };
      });
    showMarks();
  }

  $effect(() => {
    if (!view) return;
    const doc = view.state.doc;
    checkedMarks = diagnostics
      .filter((d) => d.line >= 1 && d.line <= doc.lines)
      .map((d) => {
        const line = doc.line(d.line);
        const from = Math.min(line.from + Math.max(d.column - 1, 0), line.to);
        return { from, to: Math.max(line.to, from), severity: d.severity, message: d.message, source: d.code };
      });
    showMarks();
  });

  /** Puts the cursor on `line` and scrolls to it; `focus` false leaves the keyboard where it is
   * (stepping through matches from a panel, where Enter goes to the next one). */
  export function goToLine(line: number, focus = true) {
    if (!view || line < 1) return;
    scrolledFromExplorer = !focus;
    const target = view.state.doc.line(Math.min(line, view.state.doc.lines));
    view.dispatch({ ...(focus ? {selection: {anchor:target.from}} : {}), effects: EditorView.scrollIntoView(target.from, { y: "center" }) });
    if (focus) view.focus();
  }

  export function selectRange(from:number,to:number){
    if(view && to<=view.state.doc.length)view.dispatch({selection:{anchor:from,head:to},effects:EditorView.scrollIntoView(from,{y:"center"})});
  }

  export function goToDefinition() {
    if (view) runScopeHandlers(view, new KeyboardEvent("keydown", {key:"F12"}), "editor");
  }
  export function goToPosition(pos: number) {
    if (!view) return;
    const anchor = Math.min(view.state.doc.length, pos);
    view.dispatch({selection:{anchor}, effects: EditorView.scrollIntoView(anchor, {y:"center"})});
    view.focus();
  }
  export function focus() {
    view?.focus();
  }

  /** Opens Find / Replace in the file in the editor. */
  let searching = $state(false);
  let term = $state(""), replacement = $state("");
  let caseSensitive = $state(false), regexp = $state(false), wholeWord = $state(false);
  let matches = $state(0);
  let valid = $state(false);
  export function find() {
    if (!view) return;
    const selection = view.state.selection.main;
    if (!selection.empty) term = view.state.sliceDoc(selection.from,selection.to);
    searching = true;
  }
  function openFind(dialog:HTMLDialogElement) {
    dialog.showModal();
    dialog.querySelector("input")?.select();
  }
  function closeFind() { searching=false; view?.focus(); }
  $effect(()=>{
    if(!searching || !view) return;
    void text;
    const query = new SearchQuery({search:term, replace:replacement, caseSensitive, regexp, wholeWord});
    view.dispatch({effects:setSearchQuery.of(query)});
    valid=query.valid;
    let count=0;
    if(query.valid){
      const cursor=query.getCursor(view.state);
      while(!cursor.next().done) count++;
    }
    matches=count;
  });

  /** Undoes the last edit of the file in the editor, as ⌘Z in the editor does; false when
   * there is nothing to undo. */
  export function undo(): boolean {
    return view ? undoCommand(view) : false;
  }

  export function redo(): boolean {
    return view ? redoCommand(view) : false;
  }

  /** Makes the next change from outside an undo step of its own, not joined with typing or a
   * form edit just before or after it (an explorer edit). */
  export function isolateNextChange() {
    isolateNext = true;
  }
</script>

<div class="code-editor">
  <div class="tools" aria-label="Code tools">
    {#if isTypeScript(file)}<label><input type="checkbox" checked={idsShown} onchange={toggleIds} /> Show request ids</label>{/if}
    <button class="ghost" onclick={find}>Find / Replace</button>
  </div>
  <div class="editor" bind:this={host}></div>
</div>

{#if searching}
  <dialog aria-label="Find / Replace in file" use:openFind oncancel={closeFind}>
    <header><strong>Find / Replace in file</strong><button aria-label="Close" onclick={closeFind}>×</button></header>
    <label>Find <input bind:value={term} onkeydown={e=>{if(e.key==="Enter" && matches && view){e.preventDefault();(e.shiftKey?findPrevious:findNext)(view);}}} /></label>
    <span role="status">{term && !valid ? "Invalid pattern" : matches+" match"+(matches===1?"":"es")}</span>
    <label>Replace with <input bind:value={replacement} /></label>
    <div class="find-options"><label><input type="checkbox" bind:checked={caseSensitive}/> Match case</label><label><input type="checkbox" bind:checked={wholeWord}/> Whole word</label><label><input type="checkbox" bind:checked={regexp}/> Regex</label></div>
    <div class="find-options"><button disabled={!matches} onclick={()=>view && findPrevious(view)}>Previous</button><button disabled={!matches} onclick={()=>view && findNext(view)}>Next</button><button disabled={!matches} onclick={()=>view && replaceNext(view)}>Replace</button><button disabled={!matches} onclick={()=>view && replaceAll(view)}>Replace all</button></div>
  </dialog>
{/if}
<style>
  dialog { width:min(420px,90vw); padding:16px; border:1px solid var(--line); border-radius:10px; color:var(--text); background:var(--panel) }
  dialog header, .find-options { display:flex; align-items:center; gap:8px; margin:8px 0 }
  dialog header { justify-content:space-between }
  dialog > label { display:grid; gap:4px; margin:8px 0 }
  dialog [role=status] { font-size:12px; color:var(--dim) }
  dialog::backdrop { background:#0004 }

  .code-editor { height: 100%; display: flex; flex-direction: column; min-height: 0; }
  .tools { flex: none; display: flex; gap: 6px; align-items: center; padding: 4px 8px; border-bottom: 1px solid var(--line); overflow-x: auto; }
  .tools label { display: inline-flex; align-items: center; white-space: nowrap; font-size: 12px; }
  .tools button { font-size: 11px; padding: 3px 6px; }
  :global(.cm-foldPlaceholder) { color: var(--accent); background: var(--select); border: 1px solid var(--line); font: inherit; padding: 0 6px; border-radius: 4px; }
  .editor {
    flex: 1; min-height: 0;
    overflow: hidden;
    user-select: text;
    cursor: text;
  }
</style>
