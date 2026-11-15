// Hover tooltips and go-to-definition (Ctrl-click, Cmd-click on macOS, or F12) for the YAML
// editor. What is shown and where it jumps comes from yaml-refs.ts / yaml-hover.ts; opening
// another file goes through EditorProject.open, which App.svelte provides.
import {StateEffect, StateField, type Extension} from '@codemirror/state';
import {Decoration, EditorView, hoverTooltip, keymap, type DecorationSet} from '@codemirror/view';
import {definitionsOf, loadIndex, referenceAt, type EditorProject, type ProjectIndex, type Reference} from './yaml-refs.ts';
import {hoverInfo, keyInfo, type HoverInfo} from './yaml-hover.ts';
import {schemaFor} from './yaml-schema.ts';

const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);
const modHeld = (event: MouseEvent | KeyboardEvent) => isMac ? event.metaKey : event.ctrlKey;

/** The project index, read again when the text changed or after a few seconds. */
export function indexCache(project: () => EditorProject | undefined) {
  let last: {text: string; file: string; at: number; index: Promise<ProjectIndex>} | null = null;
  return (text: string): Promise<ProjectIndex> => {
    const p = project(), file = p?.file ?? '';
    if (!last || last.text !== text || last.file !== file || Date.now() - last.at > 3000)
      last = {text, file, at: Date.now(), index: loadIndex(p, text)};
    return last.index;
  };
}

function render(info: HoverInfo): HTMLElement {
  const box = document.createElement('div');
  box.className = 'cm-bt-hover';
  const title = document.createElement('div');
  title.className = 'cm-bt-hover-title';
  title.textContent = info.title;
  box.append(title);
  for (const line of info.lines) { const p = document.createElement('div'); p.textContent = line; box.append(p); }
  if (info.code) { const pre = document.createElement('pre'); pre.textContent = info.code; box.append(pre); }
  return box;
}

const setLink = StateEffect.define<{from: number; to: number} | null>();
const linkMark = Decoration.mark({class: 'cm-bt-link'});
const link = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, tr) {
    value = value.map(tr.changes);
    for (const effect of tr.effects) if (effect.is(setLink)) value = effect.value && effect.value.to > effect.value.from ? Decoration.set([linkMark.range(effect.value.from, effect.value.to)]) : Decoration.none;
    return value;
  },
  provide: (field) => EditorView.decorations.from(field),
});
const navigable = (ref: Reference | null): ref is Reference => !!ref && ref.kind !== 'function' && ref.kind !== 'expression';

export function yamlNavigation(project: () => EditorProject | undefined): Extension {
  const index = indexCache(project);
  const label = (file: string) => file || project()?.mainLabel || 'this file';
  // Other files open as text too (scripts, CSV): only YAML is a plan.
  const isYaml = () => { const file = project()?.file; return !file || /\.ya?ml$/i.test(file); };

  async function go(view: EditorView, ref: Reference) {
    const p = project(), current = p?.file ?? '';
    const defs = definitionsOf(await index(view.state.doc.toString()), ref, current);
    const target = defs[0];
    if (!target) return;
    if (target.file === current && (target.from || target.to)) {
      view.dispatch({selection: {anchor: target.from, head: target.to}, effects: EditorView.scrollIntoView(target.from, {y: 'center'})});
      view.focus();
    } else if (p && target.file !== current) await p.open(target.file, target.line);
  }

  return [
    link,
    hoverTooltip(async (view, pos) => {
      if (!isYaml()) return null;
      const text = view.state.doc.toString();
      const ref = referenceAt(text, pos);
      if (ref) {
        const info = hoverInfo(ref, await index(text), project()?.file ?? '', label);
        return {pos: ref.from, end: ref.to, above: true, create: () => ({dom: render(info)})};
      }
      const key = keyInfo(text, pos, schemaFor(project()?.file, text));
      if (!key) return null;
      const word = view.state.wordAt(pos);
      return {pos: word?.from ?? pos, end: word?.to ?? pos, above: true, create: () => ({dom: render(key)})};
    }, {hoverTime: 350}),
    EditorView.domEventHandlers({
      mousedown(event, view) {
        if (event.button !== 0 || !modHeld(event) || !isYaml()) return false;
        const pos = view.posAtCoords({x: event.clientX, y: event.clientY});
        const ref = pos === null ? null : referenceAt(view.state.doc.toString(), pos);
        if (!navigable(ref)) return false;
        event.preventDefault();
        void go(view, ref);
        return true;
      },
      mousemove(event, view) {
        const pos = modHeld(event) && isYaml() ? view.posAtCoords({x: event.clientX, y: event.clientY}) : null;
        const ref = pos === null ? null : referenceAt(view.state.doc.toString(), pos);
        const next = navigable(ref) ? {from: ref.from, to: ref.to} : null;
        const shown = view.state.field(link).size ? view.state.field(link).iter() : null;
        if ((shown?.from ?? -1) !== (next?.from ?? -1) || (shown?.to ?? -1) !== (next?.to ?? -1)) view.dispatch({effects: setLink.of(next)});
        return false;
      },
      keyup(event, view) { if (!modHeld(event) && view.state.field(link).size) view.dispatch({effects: setLink.of(null)}); return false; },
      mouseleave(_event, view) { if (view.state.field(link).size) view.dispatch({effects: setLink.of(null)}); return false; },
    }),
    keymap.of([{key: 'F12', run: (view) => {
      if (!isYaml()) return false;
      const ref = referenceAt(view.state.doc.toString(), view.state.selection.main.head);
      if (!navigable(ref)) return false;
      void go(view, ref);
      return true;
    }}]),
    EditorView.baseTheme({
      '.cm-bt-link': {textDecoration: 'underline', cursor: 'pointer'},
      '.cm-bt-hover': {padding: '6px 9px', maxWidth: '520px', fontSize: '12px', lineHeight: '1.45'},
      '.cm-bt-hover-title': {fontFamily: 'var(--mono, monospace)', fontWeight: '600', marginBottom: '3px'},
      '.cm-bt-hover pre, .cm-bt-completion-info pre': {margin: '5px 0 0', fontFamily: 'var(--mono, monospace)', fontSize: '12px', whiteSpace: 'pre-wrap'},
      '.cm-bt-completion-info': {maxWidth: '420px', fontSize: '12px'},
      '.cm-bt-completion-info p': {margin: '0'},
    }),
  ];
}
