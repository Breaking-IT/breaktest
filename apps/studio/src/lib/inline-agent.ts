import { StateEffect, StateField, type Text } from "@codemirror/state";
import { Decoration, EditorView, WidgetType, type DecorationSet } from "@codemirror/view";

export type AskAgent = (message: string) => Promise<boolean>;

// Capture the editor snapshot, including unsaved edits. Leave room in the 32 KiB
// chat request for the question, even for minified files and large selections.
export function codeReference(doc: Text, file: string, from: number, to: number) {
  const first = doc.lineAt(from);
  const last = doc.lineAt(Math.max(from, to - 1));
  const location = file + ":" + first.number + (last.number === first.number ? "" : "-" + last.number);
  const excerpt = (start: number, end: number, limit: number) =>
    doc.sliceString(start, Math.min(end, start + limit)) + (end - start > limit ? "… [truncated]" : "");
  const target = from === to ? excerpt(first.from, first.to, 5000) : excerpt(from, to, 5000);
  const before = doc.line(Math.max(1, first.number - 2)).from;
  const after = doc.line(Math.min(doc.lines, last.number + 2)).to;
  const context = [
    doc.sliceString(Math.max(before, first.from - 600), first.from),
    excerpt(first.from, last.to, 2000),
    doc.sliceString(last.to, Math.min(after, last.to + 600)),
  ].join("");
  return {
    location, anchor: last.to,
    message: (question: string) => question.trim() + "\n\n" + (from === to ? "Line" : "Selection") +
      " at " + location + "\n" + target + "\n\nSurrounding code:\n" + context,
  };
}

const promptEffect = StateEffect.define<DecorationSet>();
export const inlineAgent = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, tr) {
    for (const effect of tr.effects) if (effect.is(promptEffect)) return effect.value;
    return tr.docChanged ? Decoration.none : value;
  },
  provide: field => EditorView.decorations.from(field),
});

export function dismissAgent(view: EditorView) {
  if (view.state.field(inlineAgent).size) view.dispatch({ effects: promptEffect.of(Decoration.none) });
}

class AgentPrompt extends WidgetType {
  readonly form = document.createElement("form");
  readonly input = document.createElement("input");

  toDOM() { return this.form; }
  // Keep CodeMirror from interpreting edits in the question as code edits.
  ignoreEvent() { return true; }
}

export function askAtSelection(view: EditorView, file: string, ask: AskAgent) {
  const { from, to } = view.state.selection.main;
  const ref = codeReference(view.state.doc, file, from, to);
  const widget = new AgentPrompt();
  const { form, input } = widget;
  form.className = "inline-agent";
  const label = document.createElement("label");
  label.textContent = "Ask Agent · " + ref.location;
  label.title = ref.location;
  input.placeholder = "Ask about this code…";
  input.setAttribute("aria-label", label.textContent);
  input.maxLength = 2000;
  const send = document.createElement("button");
  send.textContent = "Send";
  send.className = "primary";
  send.disabled = true;
  input.oninput = () => { send.disabled = !input.value.trim(); };
  const cancel = document.createElement("button");
  cancel.type = "button";
  cancel.textContent = "Esc";
  cancel.title = "Dismiss";
  form.append(label, input, send, cancel);
  const close = () => {
    if (!form.isConnected) return;
    dismissAgent(view);
    view.focus();
  };
  cancel.onclick = close;
  form.onkeydown = event => {
    event.stopPropagation();
    if (event.key === "Escape" && !event.isComposing) { event.preventDefault(); close(); }
  };
  form.onsubmit = async event => {
    event.preventDefault();
    if (send.disabled) return;
    send.disabled = input.readOnly = true;
    if (await ask(ref.message(input.value))) close();
    else {
      send.disabled = input.readOnly = false;
      label.textContent = "Could not send · Check Chat and retry";
      input.focus();
    }
  };
  const mark = Decoration.widget({ widget, block: true, side: 1 }).range(ref.anchor);
  view.dispatch({ effects: [promptEffect.of(Decoration.set(mark)), EditorView.scrollIntoView(ref.anchor, { yMargin: 100 })] });
  requestAnimationFrame(() => { if (form.isConnected) input.focus(); });
}
