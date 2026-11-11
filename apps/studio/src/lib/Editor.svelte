<script lang="ts">
  // YAML-mode: the plan as text, with the engine's own checks shown in place.
  import { onMount } from "svelte";
  import { EditorView, basicSetup } from "codemirror";
  import { EditorState, Compartment } from "@codemirror/state";
  import { keymap } from "@codemirror/view";
  import { yaml } from "@codemirror/lang-yaml";
  import { setDiagnostics, type Diagnostic as Mark } from "@codemirror/lint";
  import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
  import { tags } from "@lezer/highlight";
  import type { Diagnostic } from "./backend";

  let { text, diagnostics, onChange }: { text: string; diagnostics: Diagnostic[]; onChange: (text: string) => void } = $props();

  let host: HTMLDivElement;
  let view: EditorView | undefined;
  const readOnly = new Compartment();

  const theme = EditorView.theme({
    "&": { height: "100%", fontSize: "13px", backgroundColor: "var(--panel)", color: "var(--text)" },
    ".cm-scroller": { fontFamily: "var(--mono)", lineHeight: "1.55" },
    ".cm-gutters": { backgroundColor: "var(--panel)", color: "var(--dim)", border: "none" },
    ".cm-activeLine, .cm-activeLineGutter": { backgroundColor: "color-mix(in srgb, var(--select) 45%, transparent)" },
    "&.cm-focused": { outline: "none" },
    ".cm-cursor": { borderLeftColor: "var(--accent)" },
    "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": { backgroundColor: "var(--select)" },
    ".cm-tooltip": { backgroundColor: "var(--raised)", border: "1px solid var(--line)", color: "var(--text)", borderRadius: "6px" },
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
          yaml(),
          theme,
          syntaxHighlighting(colours),
          readOnly.of(EditorState.readOnly.of(false)),
          // The app's own shortcuts win over the editor's for these keys.
          keymap.of([{ key: "Mod-Enter", run: () => true }]),
          EditorView.updateListener.of((update) => {
            if (update.docChanged) onChange(update.state.doc.toString());
          }),
        ],
      }),
    });
    return () => view?.destroy();
  });

  // Text changed from outside (UI-mode edit, file opened): replace it, keeping the cursor.
  $effect(() => {
    if (view && text !== view.state.doc.toString()) {
      const cursor = Math.min(view.state.selection.main.head, text.length);
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text }, selection: { anchor: cursor } });
    }
  });

  $effect(() => {
    if (!view) return;
    const doc = view.state.doc;
    const marks: Mark[] = diagnostics
      .filter((d) => d.line >= 1 && d.line <= doc.lines)
      .map((d) => {
        const line = doc.line(d.line);
        const from = Math.min(line.from + Math.max(d.column - 1, 0), line.to);
        return { from, to: Math.max(line.to, from), severity: d.severity, message: d.message, source: d.code };
      });
    view.dispatch(setDiagnostics(view.state, marks));
  });

  export function goToLine(line: number) {
    if (!view || line < 1) return;
    const target = view.state.doc.line(Math.min(line, view.state.doc.lines));
    view.dispatch({ selection: { anchor: target.from }, effects: EditorView.scrollIntoView(target.from, { y: "center" }) });
    view.focus();
  }

  export function focus() {
    view?.focus();
  }
</script>

<div class="editor" bind:this={host}></div>

<style>
  .editor {
    height: 100%;
    overflow: hidden;
    user-select: text;
    cursor: text;
  }
</style>
