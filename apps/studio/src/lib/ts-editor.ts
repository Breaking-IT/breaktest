// CodeMirror glue for the TypeScript language service (ts-service.ts): completion, hover,
// signature help, and type diagnostics, for TypeScript and JavaScript files only. The service holds
// the project's files; this keeps it told about them (the open file by changes, the others by
// reading them), drops answers that arrive for an older text, and turns answers into editor UI.
import { EditorView, ViewPlugin, hoverTooltip, showTooltip, type Tooltip, type ViewUpdate } from "@codemirror/view";
import { StateEffect, StateField, type EditorState, type Extension } from "@codemirror/state";
import { autocompletion, startCompletion, type Completion, type CompletionContext, type CompletionResult, type CompletionSource } from "@codemirror/autocomplete";
import { syntaxTree } from "@codemirror/language";
import type { TsClient } from "./ts-client.ts";
import type { Completions, CompletionItem, Edit, Hover, Problem, Signature } from "./ts-service.ts";
import { PROJECT, isSource, virtualName } from "./ts-service.ts";
/** How the editor reaches the other files of a project. App.svelte provides it. */
export type EditorProject = {
  /** The open file, relative to the project folder; '' is the project's breaktest.config.ts (or the plan file). */
  file: string;
  /** Project files (relative paths); '' stands for the plan file. */
  files: string[];
  /** Name shown for file ''. */
  mainLabel?: string;
  read(file: string): Promise<string>;
  /** What identifies a file's saved content (its path, size and time of change), when known:
   * a file whose stamp did not change is not read again. Files with unsaved text have none. */
  stamp?(file: string): string | undefined;
};

/** What the editor tells the glue about the world around the open document. */
export type TsHost = {
  /** The open file in the service's file system (`/project/flows/a.ts`). */
  name(): string;
  project(): EditorProject | undefined;
  /** Type diagnostics for the open document arrived (`version` is the document's when asked). */
  problems(problems: Problem[]): void;
};

/** How the open file of an editor is named in the service. */
export function nameOf(file: string, project: EditorProject | undefined): string {
  const base = file.split(/[\\/]/).pop() || "file.ts";
  return virtualName(project && project.file ? project.file : base);
}

// ---- Document versions ---------------------------------------------------------------------

/** Counts the changes of the document: an answer is for the text it was asked about, or it is dropped. */
export const docVersion = StateField.define<number>({
  create: () => 0,
  update: (n, tr) => (tr.docChanged ? n + 1 : n),
});

// ---- Mapping the service's answers ---------------------------------------------------------

/** The icon type CodeMirror shows (`cm-completionIcon-…`) for a kind of the compiler. */
export function iconOf(kind: string): string {
  switch (kind) {
    case "method": case "construct": case "call": case "index": return "method";
    case "function": case "local function": return "function";
    case "property": case "getter": case "setter": case "accessor": return "property";
    case "const": case "enum member": return "constant";
    case "var": case "let": case "local var": case "parameter": case "using": return "variable";
    case "class": case "local class": return "class";
    case "interface": return "interface";
    case "type": case "type parameter": case "primitive type": case "alias": return "type";
    case "enum": return "enum";
    case "module": case "external module name": case "directory": case "script": case "file": return "namespace";
    case "keyword": return "keyword";
    default: return "text";
  }
}

/** The compiler's sort text ("11" for what fits the place, "15" for globals, "z…" for deprecated) as
 * CodeMirror's boost: what the compiler would list first is listed first among equal matches. */
export function boostOf(item: Pick<CompletionItem, "sortText" | "kindModifiers" | "isRecommended">): number {
  const deprecated = item.kindModifiers?.includes("deprecated") || item.sortText.startsWith("z");
  const rank = Number.parseInt(item.sortText.replace(/^z/, ""), 10);
  const base = Number.isFinite(rank) ? (15 - rank) * 10 : 0;
  return Math.max(-90, Math.min(90, base + (item.isRecommended ? 15 : 0) - (deprecated ? 60 : 0)));
}

/** Whether a completion should be asked for without being requested: while typing a word (not a
 * number), right after a dot, or right after a quote (string literal types). `before` is the
 * character before the word (the cursor, when there is no word). */
export function shouldComplete(word: string, before: string, explicit: boolean): { ask: boolean; trigger?: string } {
  if (explicit) return { ask: true, trigger: undefined };
  if (word) return { ask: !/^\d/.test(word), trigger: before === "." ? "." : undefined };
  if (before === ".") return { ask: true, trigger: "." };
  if (before === '"' || before === "'" || before === "`") return { ask: true, trigger: before };
  return { ask: false };
}

/** Whether `pos` is directly inside an object literal (or an object type): the place where a new
 * property name is expected. */
export function inObjectLiteral(state: EditorState, pos: number): boolean {
  type Node = { name: string; parent: Node | null };
  for (let node = syntaxTree(state).resolveInner(pos, -1) as Node | null; node; node = node.parent) {
    if (node.name === "ObjectExpression" || node.name === "ObjectType") return true;
    if (node.name === "Block" || node.name === "ClassBody" || node.name === "ArrayExpression" || node.name === "ArgList" || node.name === "Script") return false;
  }
  return false;
}

const element = (tag: string, className: string, text?: string) => {
  const e = document.createElement(tag);
  e.className = className;
  if (text !== undefined) e.textContent = text;
  return e;
};

/** The signature and documentation of a hover or a completion, as DOM (never as HTML text). */
export function docElement(display: string, documentation: string, tags: { name: string; text: string }[]): HTMLElement {
  const root = element("div", "cm-ts-doc");
  if (display) root.append(element("div", "cm-ts-sig", display));
  if (documentation) root.append(element("div", "cm-ts-text", documentation));
  for (const t of tags) root.append(element("div", "cm-ts-tag", t.text ? `@${t.name} ${t.text}` : `@${t.name}`));
  return root;
}

// ---- Completion ----------------------------------------------------------------------------

function completionSource(client: TsClient, host: TsHost, ready: () => Promise<void>): CompletionSource {
  return async (context: CompletionContext): Promise<CompletionResult | null> => {
    const word = context.matchBefore(/[\w$]*/);
    const wordText = word?.text ?? "", from0 = word ? word.from : context.pos;
    const before = context.state.sliceDoc(Math.max(0, from0 - 1), from0);
    const { ask, trigger } = shouldComplete(wordText, before, context.explicit);
    if (!ask) return null;
    const version = context.state.field(docVersion);
    const name = host.name();
    await ready();
    let result: Completions | null;
    try { result = await client.complete(name, context.pos, context.explicit, trigger); } catch { return null; }
    if (!result || context.aborted || context.state.field(docVersion) !== version) return null;
    const from = result.replacement ? result.replacement.start : from0;
    const inString = result.entries.length > 0 && result.entries.every((e) => e.kind === "string");
    return {
      from,
      options: result.entries.map((entry) => completionOf(entry, client, host, name, context.pos)),
      validFor: inString ? /^[\w$\-\/@]*$/ : /^[\w$]*$/,
    };
  };
}

function completionOf(entry: CompletionItem, client: TsClient, host: TsHost, file: string, pos: number): Completion {
  const imported = entry.source && entry.source.startsWith(`${PROJECT}/`) ? entry.source.slice(PROJECT.length + 1) : undefined;
  const insert = entry.insertText ?? entry.name;
  const completion: Completion = {
    label: entry.name,
    type: iconOf(entry.kind),
    boost: boostOf(entry),
    detail: imported ? `from ${imported}` : undefined,
    info: async () => {
      let details;
      try { details = await client.details(file, pos, entry.name, entry.source, entry.data); } catch { return null; }
      return details && (details.display || details.documentation) ? docElement(details.display, details.documentation, details.tags) : null;
    },
  };
  if (entry.insertText !== undefined || entry.replacementSpan || entry.hasAction) {
    completion.apply = (view, _completion, from, to) => {
      const start = entry.replacementSpan ? entry.replacementSpan.start : from;
      const end = entry.replacementSpan ? Math.max(to, entry.replacementSpan.start + entry.replacementSpan.length) : to;
      view.dispatch({ changes: { from: start, to: end, insert }, selection: { anchor: start + insert.length }, userEvent: "input.complete", scrollIntoView: true });
      // An export of another project file: its import statement goes in as a second change, when
      // the compiler has worked it out, if the text has not changed meanwhile.
      if (entry.hasAction && entry.source) {
        const version = view.state.field(docVersion);
        void client.details(host.name(), start + insert.length, entry.name, entry.source, entry.data).then((details) => {
          if (!details?.edits.length || view.state.field(docVersion) !== version) return;
          view.dispatch({ changes: details.edits.map((e: Edit) => ({ from: e.from, to: e.to, insert: e.insert })), userEvent: "input.complete" });
        }, () => {});
      }
    };
  }
  return completion;
}

// ---- Hover ---------------------------------------------------------------------------------

function hoverSource(client: TsClient, host: TsHost, ready: () => Promise<void>) {
  return hoverTooltip(async (view, pos): Promise<Tooltip | null> => {
    const version = view.state.field(docVersion);
    await ready();
    let hover: Hover | null;
    try { hover = await client.hover(host.name(), pos); } catch { return null; }
    if (!hover || view.state.field(docVersion) !== version) return null;
    return { pos: hover.start, end: hover.start + hover.length, above: true, create: () => ({ dom: docElement(hover.display, hover.documentation, hover.tags) }) };
  }, { hoverTime: 350 });
}

// ---- Signature help ------------------------------------------------------------------------

const setSignature = StateEffect.define<Tooltip | null>();
const signatureField = StateField.define<Tooltip | null>({
  create: () => null,
  update(tip, tr) {
    for (const e of tr.effects) if (e.is(setSignature)) return e.value;
    if (tip && tr.docChanged) return { ...tip, pos: tr.changes.mapPos(tip.pos) };
    return tip;
  },
  provide: (f) => showTooltip.from(f),
});

function signatureDom(help: Signature): HTMLElement {
  const item = help.items[help.active] ?? help.items[0];
  const root = element("div", "cm-ts-doc cm-ts-signature");
  const line = element("div", "cm-ts-sig");
  line.append(item.prefix);
  item.parameters.forEach((p, i) => {
    if (i) line.append(item.separator);
    line.append(element("span", i === help.activeParameter ? "cm-ts-param cm-ts-active" : "cm-ts-param", p.label));
  });
  line.append(item.suffix);
  root.append(line);
  const active = item.parameters[help.activeParameter];
  if (active?.documentation) root.append(element("div", "cm-ts-text", active.documentation));
  else if (item.documentation) root.append(element("div", "cm-ts-text", item.documentation));
  return root;
}

// ---- The plugin that keeps the service in step with the document ---------------------------

const DIAGNOSTICS_DELAY = 500;
const SYNC_EVERY = 800;

function syncPlugin(client: TsClient, host: TsHost, ready: () => Promise<void>, resync: { run: () => void }) {
  return ViewPlugin.fromClass(class {
    name = "";
    timer: ReturnType<typeof setTimeout> | undefined;
    dead = false;
    readonly view: EditorView;
    constructor(view: EditorView) {
      this.view = view;
      resync.run = () => this.open();
      this.open();
    }
    /** Tells the service the whole text of the open file (on opening it, and after a reset). */
    open() {
      this.name = host.name();
      void client.files({ [this.name]: this.view.state.doc.toString() }).catch(() => {});
      this.schedule(60);
    }
    update(update: ViewUpdate) {
      if (host.name() !== this.name) { this.open(); return; }
      if (update.docChanged) {
        const edits: Edit[] = [];
        update.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => { edits.push({ from: fromA, to: toA, insert: inserted.toString() }); });
        // Posted at once, so the service has them before any question about the new text.
        void client.edit(this.name, edits).then((known) => { if (!known && !this.dead) this.open(); }, () => {});
        this.schedule(DIAGNOSTICS_DELAY);
        this.signature(update);
        this.newProperty(update);
      } else if (update.selectionSet && update.view.state.field(signatureField, false)) {
        this.signature(update);
      }
    }
    /** Type diagnostics a moment after the last change; typing again cancels the wait and drops a late answer. */
    schedule(delay: number) {
      clearTimeout(this.timer);
      this.timer = setTimeout(() => void this.diagnose(), delay);
    }
    async diagnose() {
      const version = this.view.state.field(docVersion);
      const name = this.name;
      try {
        await ready();
        const found = await client.diagnostics(name);
        if (this.dead || this.view.state.field(docVersion) !== version || host.name() !== name) return;
        host.problems(found);
      } catch { /* the service is not available: no type diagnostics */ }
    }
    /** `(` and `,` open or move the signature tooltip; it follows the cursor while it is open. */
    signature(update: ViewUpdate) {
      const open = !!update.state.field(signatureField, false);
      const typed = update.transactions.some((tr) => tr.isUserEvent("input.type") || tr.isUserEvent("delete"));
      const char = update.state.sliceDoc(Math.max(0, update.state.selection.main.head - 1), update.state.selection.main.head);
      if (!open && !(typed && (char === "(" || char === ","))) return;
      const version = update.state.field(docVersion), pos = update.state.selection.main.head;
      void client.signature(this.name, pos, open).then((help) => {
        if (this.dead || this.view.state.field(docVersion) !== version) return;
        const tip: Tooltip | null = help ? { pos: help.start, above: true, strictSide: false, create: () => ({ dom: signatureDom(help) }) } : null;
        if (!tip && !this.view.state.field(signatureField, false)) return;
        this.view.dispatch({ effects: setSignature.of(tip) });
      }, () => {});
    }
    /** A new line inside an object literal is where a property name goes: offer the names. */
    newProperty(update: ViewUpdate) {
      const newline = update.transactions.some((tr) => tr.isUserEvent("input") && !tr.isUserEvent("input.type") && !tr.isUserEvent("input.complete") && !tr.isUserEvent("input.paste"));
      if (!newline) return;
      const head = update.state.selection.main.head, line = update.state.doc.lineAt(head);
      if (line.text.trim() !== "" || !inObjectLiteral(update.state, head)) return;
      queueMicrotask(() => { if (!this.dead) startCompletion(this.view); });
    }
    destroy() { this.dead = true; clearTimeout(this.timer); }
  });
}

/** Keeps the files of the project other than the open one in the service: read through the
 * project (unsaved text first) and sent when their text changed. At most every `SYNC_EVERY` ms unless forced. */
export function projectSync(client: TsClient, host: TsHost) {
  let last = 0;
  let running: Promise<void> | null = null;
  async function run() {
    const project = host.project();
    const active = host.name();
    const keep = new Set<string>([active]);
    const changed: Record<string, string> = {};
    if (project) {
      await Promise.all(project.files.map(async (relative) => {
        const named = relative || project.mainLabel;
        if (!named || !isSource(named)) return;
        const name = virtualName(named);
        keep.add(name);
        if (name === active) return;
        const stamp = project.stamp?.(relative);
        if (stamp !== undefined && client.stamps.get(name) === stamp && client.sent.has(name)) return;
        let text: string;
        try { text = await project.read(relative); } catch { return; }
        if (stamp !== undefined) client.stamps.set(name, stamp); else client.stamps.delete(name);
        if (client.sent.get(name) !== text) { client.sent.set(name, text); changed[name] = text; }
      }));
    }
    for (const name of [...client.sent.keys()]) if (!keep.has(name)) { client.sent.delete(name); client.stamps.delete(name); }
    await client.files(changed, [...keep]);
    last = Date.now();
  }
  return async (force = false) => {
    if (running) return running;
    if (!force && Date.now() - last < SYNC_EVERY) return;
    running = run().catch(() => {}).finally(() => { running = null; });
    return running;
  };
}

/** The extensions of a TypeScript or JavaScript file: completion, hover, signature help and the
 * diagnostics plumbing; the caller reconfigures per file. */
export function typescriptEditing(client: TsClient, host: TsHost): Extension {
  const sync = projectSync(client, host);
  const ready = () => sync(false);
  const resync = { run: () => {} };
  client.onReset = () => { void sync(true).then(() => resync.run()); };
  return [
    docVersion,
    signatureField,
    autocompletion({ override: [completionSource(client, host, ready)], activateOnTyping: true }),
    hoverSource(client, host, ready),
    syncPlugin(client, host, async () => { await sync(true); }, resync),
    EditorView.theme({
      ".cm-ts-doc": { padding: "6px 9px", maxWidth: "560px", maxHeight: "260px", overflow: "auto", fontSize: "12px", lineHeight: "1.45" },
      ".cm-ts-sig": { fontFamily: "var(--mono)", whiteSpace: "pre-wrap", color: "var(--text)" },
      ".cm-ts-text": { marginTop: "5px", whiteSpace: "pre-wrap", color: "var(--dim)", fontFamily: "var(--sans)" },
      ".cm-ts-tag": { marginTop: "2px", whiteSpace: "pre-wrap", color: "var(--dim)", fontFamily: "var(--sans)" },
      ".cm-ts-active": { fontWeight: "700", color: "var(--accent)" },
    }),
  ];
}
