import ts from 'typescript';
import { scanVars } from './list-vars.ts';
// The form fields of a TypeScript step complete `${…}`. A field is the text of a template literal
// (typescript-forms.ts): `${vu.vars.token}` is the variable `token`, written back as `vu.vars.token`
// on its own or inside a template literal, and `$${` is a `${` of the text. Offered are the
// variables a user has in this place, the project's secrets and the user's and its slot's number
// and iteration.

/** What a field can complete: the names of `vu.vars` and the project's secrets. */
export type FieldVariables = { names: string[]; secrets: string[] };
type Suggestion = { label: string; value: string; cursor: number; detail?: string };

const parse = (text: string, file: string) => ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);

/** The variables a field of a step at `at` in `text` (a file of the project) can use: the
 *  profiles' variables and the columns their CSV files declare (from the config), `columns` (read
 *  from the first line of the profiles' CSV files), the flow's override variables in the file,
 *  and what requests before the step extract or code before it assigns. Secrets are the names
 *  of the config's `secrets`. */
export function fieldVariables(config: string | undefined, text: string, at: number, columns: readonly string[] = []): FieldVariables {
  const names = new Set<string>(columns);
  const declared = (item: { detail: string }) => /^(profile variable|CSV column)/.test(item.detail);
  const secrets: string[] = [];
  if (config !== undefined && config !== text) {
    const root = parse(config, 'breaktest.config.ts');
    for (const item of scanVars(root, 'breaktest.config.ts')) if (declared(item)) names.add(item.name);
    secrets.push(...secretNames(root));
  }
  const root = parse(text, 'flow.ts');
  for (const item of scanVars(root, 'flow.ts')) if (declared(item) || item.pos < at) names.add(item.name);
  if (config === undefined || config === text) secrets.push(...secretNames(root));
  return { names: [...names].sort(), secrets: [...new Set(secrets)].sort() };
}
/** The names of `secrets: ["API_KEY", …]` of a `defineProject`. */
function secretNames(root: ts.SourceFile): string[] {
  const out: string[] = [];
  const visit = (node: ts.Node) => {
    if (ts.isPropertyAssignment(node) && (ts.isIdentifier(node.name) || ts.isStringLiteral(node.name)) && node.name.text === 'secrets' && ts.isArrayLiteralExpression(node.initializer)) {
      for (const element of node.initializer.elements) if (ts.isStringLiteralLike(element)) out.push(element.text);
    }
    ts.forEachChild(node, visit);
  };
  visit(root);
  return out;
}
/** `vu.vars.name`, or `vu.vars["a-b"]` for a name that is no identifier. */
export const varsAccess = (name: string) => /^[A-Za-z_$][\w$]*$/.test(name) ? `vu.vars.${name}` : `vu.vars[${JSON.stringify(name)}]`;

/** The text after an open `${` before the caret, when the `${` is code: `$${` is text. */
export function templatePrefix(text: string): RegExpMatchArray | null {
  const match = text.match(/\$\{([\w.$"[\]-]*)$/);
  if (!match) return null;
  let dollars = 0;
  for (let i = (match.index ?? 0) - 1; i >= 0 && text[i] === '$'; i--) dollars++;
  return dollars % 2 === 0 ? match : null;
}

/** Completions of the `${…}` the caret is in: each replaces what is typed there with the
 *  expression and its closing `}`. Typing the variable's name or its `vu.vars.` form finds it. */
export function variableInputSuggestions(variables: FieldVariables, value: string, position: number): Suggestion[] {
  const match = templatePrefix(value.slice(0, position));
  if (!match) return [];
  const typed = match[1], start = position - typed.length;
  const end = position + (value.slice(position).match(/^[\w.$"[\]-]*/)?.[0].length ?? 0);
  const suffix = value.slice(end), brace = suffix.startsWith('}') ? '' : '}';
  const short = typed.replace(/^vu\.vars\.?/, '').replace(/^vu\.?/, '');
  const fits = (expression: string, name: string) => expression.startsWith(typed) || name.toLowerCase().startsWith(short.toLowerCase());
  const make = (expression: string, detail: string, caret = expression.length + 1): Suggestion => ({ label: expression, detail, value: value.slice(0, start) + expression + brace + suffix, cursor: start + caret });
  return [
    ...variables.names.filter((name) => fits(varsAccess(name), name)).map((name) => make(varsAccess(name), 'variable')),
    ...variables.secrets.filter((name) => fits(`vu.secret("${name}")`, name)).map((name) => make(`vu.secret(${JSON.stringify(name)})`, 'secret')),
    ...(fits('vu.id', 'id') ? [make('vu.id', 'number of the virtual user')] : []),
    ...(fits('vu.iteration', 'iteration') ? [make('vu.iteration', 'iteration of the user')] : []),
    ...(fits('vu.slot', 'slot') ? [make('vu.slot', 'number of the user\'s slot, the same every iteration')] : []),
    ...(fits('vu.slotIteration', 'slotIteration') ? [make('vu.slotIteration', 'iteration of the slot, across its users')] : []),
  ];
}
/** A webview-independent popup shared by Inspector input and textarea fields. */
export function inputCompletions(host: HTMLElement, options: FieldVariables) {
  let current = options, active = 0, items: Suggestion[] = [];
  let input: HTMLInputElement | HTMLTextAreaElement | null = null;
  const popup = document.createElement('div');
  popup.id = `bt-variables-${crypto.randomUUID()}`;
  popup.className = 'variable-suggestions'; popup.setAttribute('role', 'listbox'); popup.setAttribute('aria-label', 'Variable suggestions');
  popup.hidden = true; document.body.append(popup);
  function close() { popup.hidden = true; items = []; if (input) { input.removeAttribute('aria-controls'); input.removeAttribute('aria-expanded'); input.removeAttribute('aria-activedescendant'); } input = null; }
  function choose(index: number) {
    if (!input || !items[index]) return;
    const field = input, item = items[index]; close(); field.value = item.value;
    field.dispatchEvent(new Event('input', { bubbles: true })); field.dispatchEvent(new Event('change', { bubbles: true }));
    close(); field.focus(); if (field instanceof HTMLTextAreaElement || field.type !== 'url') field.setSelectionRange(item.cursor, item.cursor);
  }
  function render() {
    if (!input) return;
    popup.replaceChildren();
    items.forEach((item, index) => { const option = document.createElement('button'); option.type = 'button'; option.tabIndex = -1; option.id = `${popup.id}-${index}`; option.setAttribute('role', 'option'); option.setAttribute('aria-selected', String(index === active)); option.textContent = item.label; if (item.detail) option.title = item.detail; option.onmousedown = e => e.preventDefault(); option.onclick = () => choose(index); popup.append(option); });
    input.setAttribute('aria-controls', popup.id); input.setAttribute('aria-expanded', 'true'); input.setAttribute('aria-activedescendant', `${popup.id}-${active}`);
    const rect = input.getBoundingClientRect(); popup.style.left = `${Math.max(8, Math.min(rect.left, window.innerWidth - 260))}px`; popup.style.width = `${Math.max(220, Math.min(rect.width, 420))}px`;
    if (rect.bottom + 180 > window.innerHeight) { popup.style.bottom = `${window.innerHeight - rect.top + 4}px`; popup.style.top = 'auto'; } else { popup.style.top = `${rect.bottom + 4}px`; popup.style.bottom = 'auto'; }
    popup.hidden = false;
    popup.children[active]?.scrollIntoView({ block: 'nearest' });
  }
  function suggest(event: Event) {
    const field = event.target;
    if (!(field instanceof HTMLTextAreaElement) && !(field instanceof HTMLInputElement && ['text', 'url', 'search'].includes(field.type))) return;
    if (field.dataset.variableHints === 'off') { close(); return; }
    let next: Suggestion[]; try { next = variableInputSuggestions(current, field.value, field.selectionStart ?? field.value.length); } catch { close(); return; }
    close(); if (!next.length) return; input = field; items = next; active = 0; render();
  }
  function keydown(event: KeyboardEvent) {
    if (!input || !items.length || event.target !== input) return;
    if (['ArrowDown', 'ArrowUp', 'Enter', 'Escape', 'Tab'].includes(event.key)) {
      if (event.key === 'Tab') { close(); return; }
      event.preventDefault(); event.stopPropagation();
      if (event.key === 'Escape') close();
      else if (event.key === 'Enter') choose(active);
      else { active = (active + (event.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length; render(); }
    }
  }
  host.addEventListener('input', suggest); host.addEventListener('focusin', suggest); host.addEventListener('focusout', close); host.addEventListener('keydown', keydown, true);
  window.addEventListener('resize', close);
  return { update(next: FieldVariables) { current = next; }, destroy() { close(); host.removeEventListener('input', suggest); host.removeEventListener('focusin', suggest); host.removeEventListener('focusout', close); host.removeEventListener('keydown', keydown, true); window.removeEventListener('resize', close); popup.remove(); } };
}
