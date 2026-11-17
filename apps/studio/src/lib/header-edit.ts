import { isMap, parseDocument } from 'yaml';
import { writeYaml } from "./yaml-write.ts";
export type HeaderEdit = {type:'add'} | {type:'remove'; name:string} | {type:'name'; name:string; value:string} | {type:'value'; name:string; value:string};
export function editHeader(text: string, path: (string | number)[], action: HeaderEdit): string {
  const doc = parseDocument(text);
  if (doc.errors.length) throw new Error('The form cannot be read. Select the step again.');
  if (!doc.hasIn(path)) doc.setIn(path, doc.createNode({}));
  const map = doc.getIn(path, true);
  if (!isMap(map)) throw new Error('Headers must be a name/value mapping.');
  const keys = map.items.map(p => String(p.key));
  if (action.type === 'add') {
    let key = 'X-Header', i = 1;
    while (keys.some(k => k.toLowerCase() === key.toLowerCase())) key = `X-Header-${++i}`;
    map.set(key, '');
  } else if (action.type === 'name') {
    const value = action.value.trim();
    if (!/^[!#$%&'*+.^_`|~0-9a-z-]+$/i.test(value)) throw new Error('Enter a valid HTTP header name.');
    if (keys.some(k => k !== action.name && k.toLowerCase() === value.toLowerCase())) throw new Error('That header already exists (names are case-insensitive).');
    const pair = map.items.find(p => String(p.key) === action.name);
    if (!pair) throw new Error('The header changed. Select it again.');
    pair.key = doc.createNode(value);
  } else if (action.type === 'remove') map.delete(action.name);
  else map.set(action.name, action.value);
  return writeYaml(doc);
}
