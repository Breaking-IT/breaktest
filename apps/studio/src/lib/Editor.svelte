<script lang="ts">
  // Code-mode: the project's files as text. TypeScript files get the language service (completion,
  // hover, type errors); every file shows the engine's own checks in place.
  import { onMount } from "svelte";
  import { EditorView, basicSetup } from "codemirror";
  import { EditorState, EditorSelection, Compartment, Prec, Annotation } from "@codemirror/state";
  import { textChange, withLf } from "./text-change";
  import { timed } from "./perf";
  import { keymap, runScopeHandlers } from "@codemirror/view";
  import { completionStatus, hasNextSnippetField, hasPrevSnippetField } from "@codemirror/autocomplete";
  import { indentUnit } from "@codemirror/language";
  import { search, openSearchPanel } from "@codemirror/search";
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
  import { newlineIndent, tabIndent } from "./tab-indent";
  import { formatFile } from "./format-file";
  import { switchFile } from "./editor-files";
  import { beautify, unbeautify } from "./beautify";
  import { askAtSelection, dismissAgent, inlineAgent, type AskAgent } from "./inline-agent";
  import EditorMenu from "./EditorMenu.svelte";

  // `project` (optional) lets the language service see the other files of a project.
  // `file` names the document: each file keeps its own editor state and undo history.
  // `readonly`: the text is shown, not edited (the preview of a file too large to edit).
  let { text, diagnostics, onChange, onAsk, onPointerEdit, project, file = "", readonly = false, idsShown }: { idsShown: boolean; text: string; diagnostics: Diagnostic[]; onChange: (text: string) => void; onAsk?: AskAgent; onPointerEdit?:()=>void; project?: EditorProject; file?: string; readonly?: boolean } = $props();

  let host: HTMLDivElement;
  let view: EditorView | undefined;
  // A local edit already sent this exact string to the parent. Avoid flattening the
  // entire CodeMirror document again when the parent echoes it back.
  let lastPublished: { doc: EditorState["doc"]; text: string } | undefined;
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
  const idPreference = new Compartment();
  $effect(() => {
    const shown = idsShown;
    if (view && view.state.facet(showRequestIds) !== shown)
      view.dispatch({ effects: idPreference.reconfigure(showRequestIds.of(shown)) });
  });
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
    // Keep the green highlight on the selection. CodeMirror draws it below the
    // text, so the active-line tint would otherwise dim the selected range.
    "&:has(.cm-selectionBackground) .cm-activeLine": { backgroundColor: "transparent" },
    "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, & > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, ::selection": {
      backgroundColor: "light-dark(color-mix(in srgb, var(--ok) 45%, var(--panel)), #99ff7780)",
    },
    ".cm-content ::selection": { color: "#091409" },
    ".cm-selectionMatch": { backgroundColor: "color-mix(in srgb, var(--select) 78%, var(--panel))" },
    ".cm-tooltip": { backgroundColor: "var(--raised)", border: "1px solid var(--line)", color: "var(--text)", borderRadius: "6px" },
    ".cm-foldPlaceholder": { backgroundColor: "var(--select)", color: "var(--accent)", border: "1px solid var(--line)", fontFamily: "var(--mono)", padding: "0 6px", marginLeft: "6px", cursor: "pointer" },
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
          basicSetup, inlineAgent, search({top:true}),
          language.of(syntaxFor()),
          assist.of(assistFor()),
          indentUnit.of("  "), idPreference.of(showRequestIds.of(idsShown)),
          Prec.lowest(keymap.of([tabIndent])),
          Prec.high(keymap.of([newlineIndent])),
          theme,
          syntaxHighlighting(colours),
          readOnly.of(EditorState.readOnly.of(readonly)),
          // The app's own shortcuts win over the editor's for these keys.
          keymap.of([{ key: "Meta-j", run: askHere }, { key: "Ctrl-j", run: askHere }, { key: "Mod-Enter", run: () => true }, { key: "Shift-Alt-f", run: () => { beautifyNow(); return true; } }]),
          Prec.highest(EditorView.domEventHandlers({ mousedown(event, editor) {
            onPointerEdit?.();
            if (event.button === 2) { rightClick(event, editor); return true; }
            if (event.button === 0 && !editor.hasFocus) {
              // WebKit can scroll back to the old caret on focus. Finish the focus
              // transfer before CodeMirror resolves the click and starts its drag.
              const scroller = editor.scrollDOM;
              const { scrollTop, scrollLeft } = scroller;
              editor.focus();
              scroller.scrollTop = scrollTop;
              scroller.scrollLeft = scrollLeft;
            }
            return false;
          }, keydown: (event, editor) => { escapeStaysInEditor(event, editor); return false; },
          contextmenu: (event) => { openMenu(event); return true; } })),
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
      dismissAgent(view);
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
    const next = withLf(text);
    if (next === current) return;
    const change = textChange(current, next);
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
  export function goToLine(line: number, focus = true, column = 1) {
    if (!view || line < 1) return;
    const target = view.state.doc.line(Math.min(line, view.state.doc.lines));
    const anchor = Math.min(target.to, target.from + Math.max(0, column - 1));
    view.dispatch({ selection: {anchor}, effects: EditorView.scrollIntoView(anchor, { y: "center" }) });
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
  /** Where the cursor is, in the editor's positions (a line ending counts once); null before
   * the editor is there. */
  export function cursor(): number | null {
    return view ? view.state.selection.main.head : null;
  }

  // The right-click menu. A right click outside the selection puts the cursor there first, as a
  // left click would; inside it the selection stays, for Cut, Copy or Beautify.
  let menu = $state<{ x: number; y: number; selected: boolean; beautify: ReturnType<typeof beautifyHere>; unbeautify: ReturnType<typeof beautifyHere> } | null>(null);
  /** A short message in the tool bar (why Beautify did nothing, how to paste); goes away. */
  let notice = $state("");
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  function say(message: string) {
    notice = message;
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => notice = "", 5000);
  }
  function rightClick(event: MouseEvent, editor: EditorView) {
    // Without this, WebKit selects the word under the pointer.
    event.preventDefault();
    const pos = editor.posAtCoords({ x: event.clientX, y: event.clientY });
    if (!editor.hasFocus) {
      const { scrollTop, scrollLeft } = editor.scrollDOM;
      editor.focus();
      editor.scrollDOM.scrollTop = scrollTop;
      editor.scrollDOM.scrollLeft = scrollLeft;
    }
    if (pos !== null && !editor.state.selection.ranges.some((r) => !r.empty && r.from <= pos && pos <= r.to)) editor.dispatch({ selection: { anchor: pos } });
  }
  /** What Beautify (or Unbeautify, `oneLine`) would do with the selection, or why it would not. */
  function beautifyHere(oneLine = false) {
    if (!view) return { reason: "No file" };
    if (view.state.doc.length > 5_000_000) return { reason: "The file is too large" };
    const { from, to } = view.state.selection.main;
    return (oneLine ? unbeautify : beautify)(view.state.doc.toString(), from, to, isTypeScript(file));
  }
  function askHere() {
    if (!view || !onAsk || readonly) return false;
    askAtSelection(view, file, onAsk);
    return true;
  }
  function openMenu(event: MouseEvent) {
    event.preventDefault();
    if (!view) return;
    menu = { x: event.clientX, y: event.clientY, selected: !view.state.selection.main.empty, beautify: beautifyHere(), unbeautify: beautifyHere(true) };
  }
  function closeMenu() {
    if (!menu) return;
    menu = null;
    view?.focus();
  }
  /** Beautify (or Unbeautify, `oneLine`) as one undo step of its own; the result is selected. */
  function beautifyNow(oneLine = false) {
    if (!view) return;
    if (readonly) { say("This file is read-only."); return; }
    const result = beautifyHere(oneLine);
    if ("reason" in result) { say(`${oneLine ? "Unbeautify" : "Beautify"}: ${result.reason}.`); return; }
    view.dispatch({
      changes: { from: result.from, to: result.to, insert: result.insert },
      selection: EditorSelection.range(result.from, result.from + result.insert.length),
      userEvent: "input.format", annotations: isolateHistory.of("full"), scrollIntoView: true,
    });
    view.focus();
  }
  /** Copy and Cut go through the editor's own clipboard handling, as ⌘C and ⌘X do. */
  function clipboard(kind: "copy" | "cut") {
    if (!view) return;
    view.focus();
    if (document.execCommand(kind)) return;
    const { state } = view;
    const text = state.selection.ranges.filter((r) => !r.empty).map((r) => state.sliceDoc(r.from, r.to)).join(state.lineBreak);
    void navigator.clipboard?.writeText(text).then(() => {
      if (kind === "cut" && view && !view.state.readOnly) view.dispatch(view.state.replaceSelection(""), { userEvent: "delete.cut" });
    }, () => say(`Press ${navigator.platform.includes("Mac") ? "⌘" : "Ctrl+"}${kind === "cut" ? "X" : "C"} to ${kind}.`));
  }
  async function paste() {
    if (!view) return;
    view.focus();
    try {
      const text = await navigator.clipboard.readText();
      if (view && !view.state.readOnly) view.dispatch(view.state.replaceSelection(text), { userEvent: "input.paste", scrollIntoView: true });
    } catch {
      say(`Press ${navigator.platform.includes("Mac") ? "⌘" : "Ctrl+"}V to paste.`);
    }
  }
  function selectAll() {
    if (!view) return;
    view.dispatch({ selection: { anchor: 0, head: view.state.doc.length } });
    view.focus();
  }

  export async function format() {
    if (!view || readonly || !isTypeScript(file)) return;
    const { doc, selection } = view.state;
    const target = file;
    if (doc.length > 5_000_000) return say("This file is too large to format.");
    try {
      const { formatted, cursorOffset } = await formatFile(doc.toString(), selection.main.head);
      if (target !== file || view.state.doc !== doc) return;
      if (formatted === doc.toString()) return say("Already formatted.");
      view.dispatch({
        changes: { from: 0, to: doc.length, insert: formatted },
        selection: { anchor: cursorOffset }, userEvent: "input.format",
        annotations: isolateHistory.of("full"), scrollIntoView: true,
      });
      view.focus();
    } catch (error) {
      if (file === target) say(String(error).split("\n")[0]);
    }
  }

  /** Opens Find / Replace in the file in the editor. */
  export function find() {
    if (view) openSearchPanel(view);
  }
  function localFind(node:HTMLElement) {
    node.addEventListener("studio-find",find);
    return {destroy(){node.removeEventListener("studio-find",find);}};
  }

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

<div class="code-editor" data-local-find use:localFind>
  {#if notice}<span class="notice" role="status">{notice}</span>{/if}
  <div class="editor" bind:this={host}></div>
</div>
{#if menu}<EditorMenu {...menu} onAsk={onAsk && !readonly ? askHere : undefined} {readonly} onCut={() => clipboard("cut")} onCopy={() => clipboard("copy")} onPaste={paste} onSelectAll={selectAll} onBeautify={() => beautifyNow()} onUnbeautify={() => beautifyNow(true)} onClose={closeMenu} />{/if}

<style>
  /* Keep CodeMirror’s sticky panels inside the editor’s stacking context. */
  .code-editor { isolation: isolate; height: 100%; display: flex; flex-direction: column; min-height: 0; }
  .editor { container-type:inline-size; }
  .editor :global(.inline-agent) {
    display:grid; grid-template-columns:minmax(0,1fr) auto auto; gap:6px; padding:9px;
    box-sizing:border-box; width:min(520px, 100cqi - 80px); border:1px solid var(--accent);
    background:var(--raised); border-radius:7px; font:13px var(--sans); white-space:normal;
  }
  .editor :global(.inline-agent label) { grid-column:1/-1; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; font-size:12px; }
  .editor :global(.inline-agent input) { min-width:0; width:100%; }
  .editor :global(.cm-panel.cm-search) {
    display:grid; align-items:center; justify-content:start;
    grid-template-columns:minmax(110px, 260px) repeat(6,max-content);
    grid-template-areas:"find next prev all case regex word" "with one bulk bulk . . .";
    gap:4px 6px; padding:6px 30px 6px 8px; font:12px var(--sans);
  }
  .editor :global(.cm-search [name=search]) { grid-area:find; }
  .editor :global(.cm-search input[name=replace]) { grid-area:with; }
  .editor :global(.cm-search [name=next]) { grid-area:next; }
  .editor :global(.cm-search [name=prev]) { grid-area:prev; }
  .editor :global(.cm-search [name=select]) { grid-area:all; }
  .editor :global(.cm-search button[name=replace]) { grid-area:one; }
  .editor :global(.cm-search [name=replaceAll]) { grid-area:bulk; justify-self:start; }
  .editor :global(.cm-search label:has([name=case])) { grid-area:case; }
  .editor :global(.cm-search label:has([name=re])) { grid-area:regex; }
  .editor :global(.cm-search label:has([name=word])) { grid-area:word; }
  .editor :global(.cm-panel.cm-search .cm-textfield), .editor :global(.cm-panel.cm-search .cm-button) {
    box-sizing:border-box; margin:0; height:25px; padding:2px 8px; border:1px solid var(--line); border-radius:4px; font:inherit; color:var(--text);
  }
  .editor :global(.cm-search .cm-textfield) { min-width:0; width:100%; background:var(--bg); }
  .editor :global(.cm-search .cm-button) { background:var(--panel); text-transform:capitalize; }
  .editor :global(.cm-panel.cm-search label) { display:flex; align-items:center; gap:4px; margin:0; font:inherit; color:var(--dim); }
  .editor :global(.cm-panel.cm-search input[type=checkbox]) { margin:0; }
  .editor :global(.cm-search br) { display:none; }
  @container (max-width:620px) {
    .editor :global(.cm-panel.cm-search) {
      grid-template-columns:minmax(90px,220px) repeat(3,max-content);
      grid-template-areas:"find next prev all" "with one bulk bulk" "case regex word word";
    }
  }
  @container (max-width:335px) {
    .editor :global(.cm-panel.cm-search) {
      grid-template-columns:repeat(3,minmax(0,1fr)); justify-content:stretch;
      grid-template-areas:"find find find" "next prev all" "with with with" "one bulk bulk" "case regex word";
    }
  }
  .notice { font-size: 11px; color: var(--dim); padding: 5px 10px; overflow-wrap: anywhere; }
  :global(.cm-foldPlaceholder) { color: var(--accent); background: var(--select); border: 1px solid var(--line); font: inherit; padding: 0 6px; border-radius: 4px; }
  .editor {
    flex: 1; min-height: 0;
    overflow: hidden;
    user-select: text;
    cursor: text;
  }
</style>
