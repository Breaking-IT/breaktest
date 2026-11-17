<script lang="ts">
  // YAML-mode: the plan as text, with the engine's own checks shown in place.
  import { onMount } from "svelte";
  import { EditorView, basicSetup } from "codemirror";
  import { EditorState, Compartment, Prec, Annotation } from "@codemirror/state";
  import { textChange } from "./text-change";
  import { timed } from "./perf";
  import { keymap } from "@codemirror/view";
  import { autocompletion, completionStatus, hasNextSnippetField, hasPrevSnippetField } from "@codemirror/autocomplete";
  import { indentUnit } from "@codemirror/language";
  import { indexCache, yamlNavigation } from "./yaml-navigate";
  import { indentWidth, yamlIndentKeys } from "./yaml-indent";
  import { namesOf, type EditorProject, type ProjectIndex } from "./yaml-refs";
  import { openSearchPanel } from "@codemirror/search";
  import { breaktestVariables } from "./yaml-variables";
  import { planCompletion } from "./yaml-complete";
  import { typescriptEditing, nameOf } from "./ts-editor";
  import { tsClient } from "./ts-client";
  import type { Problem } from "./ts-service";
  import { yaml } from "@codemirror/lang-yaml";
  import { javascript } from "@codemirror/lang-javascript";
  import { isTypeScript } from "./typescript-plan";
  import { setDiagnostics, type Diagnostic as Mark } from "@codemirror/lint";
  import { unfoldAll, HighlightStyle, syntaxHighlighting } from "@codemirror/language";
  import { tags } from "@lezer/highlight";
  import { collapseNamed, namedYamlFolding, revealLine } from "./yaml-fold";
  import type { Diagnostic } from "./backend";
  import { diagnosticRange, hideRecordingIds, setShowRecordingIds } from "./yaml-rec-hide";
  import { showRecordingIds, storeShowRecordingIds } from "./yaml-rec";
  import { undo as undoCommand, redo as redoCommand, isolateHistory } from "@codemirror/commands";
  import { Transaction } from "@codemirror/state";
  import { switchFile } from "./editor-files";

  // `project` (optional) lets hover, go-to-definition and completion see the other files of a
  // project and open them; without it the editor works on its own text only.
  // `file` names the document: each file keeps its own editor state and undo history.
  let { text, diagnostics, onChange, project, file = "" }: { text: string; diagnostics: Diagnostic[]; onChange: (text: string) => void; project?: EditorProject; file?: string } = $props();

  let host: HTMLDivElement;
  // Request ids (`id: api-csrf`, or the old `rec: h3b0`) are hidden in the text unless turned on; the file keeps them.
  let showIds = $state(showRecordingIds());
  let view: EditorView | undefined;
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
  const indentation = new Compartment();
  const language = new Compartment();
  // YAML files complete from the plan's schemas; TypeScript and JavaScript files from the language
  // service (ts-editor.ts), which also hovers and type-checks them.
  const assist = new Compartment();
  const yamlAssist = () => autocompletion({ override: [planCompletion(() => ({
    file: project?.file,
    names: (kind) => kind === "file" ? (project?.files ?? []) : known ? namesOf(known, kind) : [],
    variables: () => known ? namesOf(known, "variable") : [],
  }))] });
  const assistFor = () => isTypeScript(file) ? typescriptEditing(tsClient(), { name: () => nameOf(file, project), project: () => project, problems: showTypeProblems }) : yamlAssist();
  const syntaxFor = () => isTypeScript(file) ? [javascript({typescript:true})] : [yaml(), breaktestVariables, yamlNavigation(() => project), namedYamlFolding, Prec.high(keymap.of(yamlIndentKeys))];
  const unitFor = (doc: string) => indentUnit.of(" ".repeat(indentWidth(doc)));
  // Names from the other files of the project, refreshed in the background for completion.
  const projectIndex = indexCache(() => project);
  let known: ProjectIndex | null = null;
  let refreshTimer: ReturnType<typeof setTimeout> | undefined;
  function refreshKnown(doc: string) {
    clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => projectIndex(doc).then((index) => (known = index), () => {}), 600);
  }

  const theme = EditorView.theme({
    "&": { height: "100%", fontSize: "13px", backgroundColor: "var(--panel)", color: "var(--text)" },
    ".cm-bt-variable, .cm-bt-variable *": { color: "var(--variable) !important" },
    ".cm-bt-variable": { backgroundColor: "color-mix(in srgb, var(--variable) 12%, transparent)", borderRadius: "2px", fontWeight: "600" },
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
          basicSetup,
          language.of(syntaxFor()),
          assist.of(assistFor()),
          indentation.of(unitFor(text)),
          hideRecordingIds(showIds),
          theme,
          syntaxHighlighting(colours),
          readOnly.of(EditorState.readOnly.of(false)),
          // The app's own shortcuts win over the editor's for these keys.
          keymap.of([{ key: "Mod-Enter", run: () => true }]),
          Prec.highest(EditorView.domEventHandlers({ keydown: (event, editor) => { escapeStaysInEditor(event, editor); return false; } })),
          EditorView.updateListener.of((update) => {
            if (!update.docChanged) return;
            // The marks kept for the next combined list move with the text, as the shown ones do.
            const move = (m: Mark): Mark => ({ ...m, from: update.changes.mapPos(m.from), to: update.changes.mapPos(m.to, -1) });
            checkedMarks = checkedMarks.map(move);
            typeMarks = typeMarks.map(move);
            const doc = update.state.doc.toString();
            // Text set from outside is the app's already.
            if (!update.transactions.some((tr) => tr.annotation(external))) onChange(doc);
            if (project && !isTypeScript(file)) refreshKnown(doc);
          }),
        ],
      }),
    });
    shownFile = file;
    // New files start from a state without the per-language assistance; opening a file sets it.
    blank = view.state.update({ effects: assist.reconfigure([]) }).state;
    return () => { clearTimeout(refreshTimer); view?.destroy(); };
  });

  /** The states of the files that are not in the editor, by file; a file seen for the first
   * time starts from the first state (its settings), without its history. */
  const states = new Map<string, EditorState>();
  let shownFile = "";
  let blank: EditorState | undefined;
  /** Whether the next change from outside is an undo step of its own (an explorer edit). */
  let isolateNext = false;
  const fresh = (doc: string) => blank!.update({ changes: { from: 0, to: blank!.doc.length, insert: doc }, effects: indentation.reconfigure(unitFor(doc)), annotations: Transaction.addToHistory.of(false) }).state;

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
      view.dispatch({ effects: [language.reconfigure(syntaxFor()), assist.reconfigure(assistFor())] });
      view.dispatch({ effects: setShowRecordingIds.of(showIds) });
      if (next.change) view.dispatch({ changes: next.change, annotations: external.of(true) });
      return;
    }
    const current = view.state.doc.toString();
    if (text === current) return;
    const change = textChange(current, text);
    const unit = unitFor(text), effects = indentWidth(text) === indentWidth(current) ? [] : [indentation.reconfigure(unit)];
    const annotations = isolateNext ? [external.of(true), isolateHistory.of("full")] : [external.of(true)];
    isolateNext = false;
    timed("editor-update", () => view!.dispatch({ changes: change, effects, annotations }));
  });

  $effect(() => { if (view && project && !isTypeScript(file)) refreshKnown(view.state.doc.toString()); });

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
    const doc = view.state.doc, editor = view;
    void showIds; // shown again where they point once the ids are shown or hidden
    checkedMarks = diagnostics
      .filter((d) => d.line >= 1 && d.line <= doc.lines)
      .map((d) => {
        const line = doc.line(d.line);
        const at = Math.min(line.from + Math.max(d.column - 1, 0), line.to);
        // A diagnostic about a hidden recording id is shown on the line of its request.
        const { from, to, hidden } = diagnosticRange(editor.state, at, Math.max(line.to, at));
        return { from, to, severity: d.severity, message: hidden ? `${d.message} (line ${d.line}: recording id, hidden)` : d.message, source: d.code };
      });
    showMarks();
  });

  /** Puts the cursor on `line` and scrolls to it; `focus` false leaves the keyboard where it is
   * (stepping through matches from a panel, where Enter goes to the next one). */
  export function goToLine(line: number, focus = true) {
    if (!view || line < 1) return;
    const target = view.state.doc.line(Math.min(line, view.state.doc.lines));
    view.dispatch({ selection: { anchor: target.from }, effects: [...(isTypeScript(file) ? [] : revealLine(view.state, target.from)), EditorView.scrollIntoView(target.from, { y: "center" })] });
    if (focus) view.focus();
  }

  function toggleIds() {
    showIds = !showIds;
    storeShowRecordingIds(showIds);
    view?.dispatch({ effects: setShowRecordingIds.of(showIds) });
  }

  export function focus() {
    view?.focus();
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

<div class="yaml-editor">
  <div class="fold-toolbar" aria-label={isTypeScript(file) ? "Source tools" : "YAML folding"}>
    <button class="ghost" onclick={() => {if(view)openSearchPanel(view);}}>Find / Replace</button>
    {#if !isTypeScript(file)}
    <button class="ghost" disabled={isTypeScript(file)} onclick={() => { if (view) { unfoldAll(view); view.dispatch({ effects: collapseNamed(view.state) }); } }}>Collapse all</button>
    <button class="ghost" disabled={isTypeScript(file)} onclick={() => { if (view) { unfoldAll(view); view.dispatch({ effects: collapseNamed(view.state, true) }); } }}>Collapse requests</button>
    <button class="ghost" onclick={() => { if (view) unfoldAll(view); }}>Expand all</button>
    <label class="toggle" title="Requests imported from a HAR keep an id that links them to their recording (id: …, or the old rec: …). Hidden ids stay in the file."><input type="checkbox" checked={showIds} onchange={toggleIds} /> Show recording ids</label>
    <span>Collapsed steps keep their names</span>
    {/if}
  </div>
  <div class="editor" bind:this={host}></div>
</div>

<style>
  .yaml-editor { height: 100%; display: flex; flex-direction: column; min-height: 0; }
  .fold-toolbar { flex: none; display: flex; gap: 6px; align-items: center; padding: 4px 8px; border-bottom: 1px solid var(--line); overflow-x: auto; }
  .fold-toolbar button { font-size: 11px; padding: 3px 6px; }
  .fold-toolbar .toggle { display: inline-flex; align-items: center; gap: 4px; font-size: 11px; color: var(--dim); white-space: nowrap; cursor: pointer; }
  .fold-toolbar .toggle input { accent-color: var(--accent); margin: 0; }
  .fold-toolbar span { font-size: 11px; color: var(--dim); margin-left: auto; white-space: nowrap; }
  :global(.cm-foldPlaceholder) { color: var(--accent); background: var(--select); border: 1px solid var(--line); font: inherit; padding: 0 6px; border-radius: 4px; }
  .editor {
    flex: 1; min-height: 0;
    overflow: hidden;
    user-select: text;
    cursor: text;
  }
</style>
