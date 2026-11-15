// What a hover over the plan shows: the headers of a header set, a variable's value or where it
// comes from, what a function does, and the schema's description of a key. Plain data, so it
// can be tested without an editor; yaml-navigate.ts turns it into a tooltip.
import {definitionsOf, nodeAt, type Definition, type ProjectIndex, type Reference} from './yaml-refs.ts';
import {templateFunctions} from './template-functions.ts';
import {keyOptions, schemasAt, type Schema} from './yaml-schema.ts';

export type HoverInfo = {title: string; lines: string[]; code?: string};
const MAX = 8;

const where = (d: Definition, label: (file: string) => string) => `${label(d.file)}:${d.line}`;
const KIND_NAMES: Record<string, string> = {headerSet: 'Header set', sharedBlock: 'Shared transaction', flow: 'Flow', profile: 'Profile', file: 'File'};

/** Hover text for a reference; `label` names a project file ('' is the plan). */
export function hoverInfo(ref: Reference, index: ProjectIndex, current = '', label: (file: string) => string = (f) => f || 'this file'): HoverInfo {
  if (ref.kind === 'function') {
    const fn = templateFunctions.find((f) => f.name === ref.name);
    return fn ? {title: fn.signature, lines: [fn.description]} : {title: `${ref.name}()`, lines: ['Not a known template function.']};
  }
  if (ref.kind === 'expression') return {title: 'JavaScript expression', lines: ['Evaluated when the value is used; its result is sent as text.']};
  const defs = definitionsOf(index, ref, current);
  if (ref.kind === 'variable') return variableInfo(ref, defs, index, label);
  const title = `${KIND_NAMES[ref.kind] ?? ref.kind} ${ref.name}`;
  if (ref.kind === 'file') return {title, lines: [index.files[ref.name] !== undefined ? 'Project YAML file.' : 'Path relative to the project folder.'], code: undefined};
  if (!defs.length) return {title, lines: [`No ${(KIND_NAMES[ref.kind] ?? ref.kind).toLowerCase()} with this name in the project.`]};
  const d = defs[0];
  const lines = [`Defined in ${where(d, label)}` + (defs.length > 1 ? ` (and ${defs.length - 1} more)` : '')];
  if (ref.kind === 'headerSet') return {title, lines, code: d.headers?.length ? d.headers.map(([k, v]) => `${k}: ${v}`).join('\n') : '(no headers)'};
  if (ref.kind === 'profile') {
    const vars = index.definitions.filter((v) => v.kind === 'variable' && v.profile === ref.name && v.source === 'profile');
    const code = [...(d.value ? [`baseUrl: ${d.value}`] : []), ...vars.slice(0, MAX).map((v) => `${v.name}: ${v.value}`)];
    return {title, lines, code: code.length ? code.join('\n') : undefined};
  }
  if (ref.kind === 'flow' && d.value && d.value !== ref.name) lines.push(`Name: ${d.value}`);
  return {title, lines};
}

function variableInfo(ref: Reference, defs: Definition[], index: ProjectIndex, label: (file: string) => string): HoverInfo {
  const title = '${' + ref.name + '}';
  if (!defs.length) {
    const csv = [...new Set(index.unreadCsv.map((d) => d.detail))];
    return {title, lines: csv.length
      ? [`Not defined in the plan; it may be a column of ${csv.join(', ')} (file not read).`]
      : ['Not defined in this project. An unset variable is sent as written.']};
  }
  const lines: string[] = [];
  // Values known before the run: per profile, and a flow's overrides on top of them.
  const profiles = defs.filter((d) => d.source === 'profile' || d.source === 'profileFile');
  const overrides = defs.filter((d) => d.source === 'override');
  const known = [
    ...profiles.slice(0, MAX).map((d) => `${d.profile ?? '?'}: ${d.value ?? ''}` + (d.source === 'profileFile' ? `   (${d.detail})` : '')),
    ...overrides.slice(0, MAX).map((d) => `flow ${d.flow}: ${d.value ?? ''}`),
  ];
  const code = known.length ? known.join('\n') : undefined;
  if (profiles.length) lines.push(`Profile variable (${label(profiles[0].file)})`);
  for (const d of overrides.slice(0, MAX)) lines.push(`Set by the overrides of flow ${d.flow} at ${where(d, label)}`);
  for (const d of defs.filter((d) => !profiles.includes(d) && !overrides.includes(d)).slice(0, MAX)) {
    const at = where(d, label);
    switch (d.source) {
      case 'set': lines.push(/\$\{/.test(d.value ?? '') ? `Set to \`${d.value}\` at ${at} (computed when it runs)` : `Set to \`${d.value}\` at ${at}`); break;
      case 'extract': lines.push(`Extracted by request "${d.value}"${d.detail ? ` with ${d.detail}` : ''} at ${at}`); break;
      case 'csv': lines.push(`Column of ${d.detail}${d.profile ? ` (profile ${d.profile})` : ''}, read at ${at}`); break;
      case 'script': lines.push(`Set by ${d.detail === 'inline script' ? 'an inline script' : `script ${d.detail}`} at ${at}`); break;
      case 'loop': lines.push(`Loop variable (${d.detail}) at ${at}`); break;
      default: lines.push(`${d.detail ?? 'Set'} at ${at}`);
    }
  }
  if (ref.name !== defs[0].name) lines.unshift(`From extractor \`${defs[0].name}\` with \`which: all\`.`);
  return {title, lines, code};
}

/** The schema's description of the key under `pos`, or null. */
export function keyInfo(text: string, pos: number, root: Schema): HoverInfo | null {
  const hit = nodeAt(text, pos);
  if (!hit?.key) return null;
  const key = String(hit.path.at(-1));
  const option = keyOptions(root, schemasAt(root, hit.path.slice(0, -1))).find((o) => o.key === key);
  if (!option) return null;
  return {title: key + (option.type ? ` — ${option.type}` : ''), lines: option.description ? [option.description.replace(/\s*\n\s*/g, ' ')] : []};
}
