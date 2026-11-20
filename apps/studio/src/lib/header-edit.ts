import { deleteIn, getIn, isObject, renameIn, setIn, type Json } from "./form-value.ts";
export type HeaderEdit = {type:'add'} | {type:'remove'; name:string} | {type:'name'; name:string; value:string} | {type:'value'; name:string; value:string} | {type:'move'; name:string; by:-1 | 1};
/** The form model with one edit of the headers at `path`: names keep their place and stay unique
 * regardless of case. */
export function editHeader(data: unknown, path: (string | number)[], action: HeaderEdit): Json {
  let next = (getIn(data, path) === undefined ? setIn(data, path, {}) : data) as Json;
  const map = getIn(next, path);
  if (!isObject(map)) throw new Error('Headers must be a name/value mapping.');
  const keys = Object.keys(map);
  if (action.type === 'add') {
    let key = 'X-Header', i = 1;
    while (keys.some(k => k.toLowerCase() === key.toLowerCase())) key = `X-Header-${++i}`;
    next = setIn(next, [...path, key], '');
  } else if (action.type === 'name') {
    const value = action.value.trim();
    if (!/^[!#$%&'*+.^_`|~0-9a-z-]+$/i.test(value)) throw new Error('Enter a valid HTTP header name.');
    if (keys.some(k => k !== action.name && k.toLowerCase() === value.toLowerCase())) throw new Error('That header already exists (names are case-insensitive).');
    if (!keys.includes(action.name)) throw new Error('The header changed. Select it again.');
    next = renameIn(next, path, action.name, value);
  } else if (action.type === 'move') {
    const index = keys.indexOf(action.name);
    if (index < 0) throw new Error('The header changed. Select it again.');
    const target = index + action.by;
    if (target < 0 || target >= keys.length) return next;
    [keys[index], keys[target]] = [keys[target], keys[index]];
    next = setIn(next, path, Object.fromEntries(keys.map(key => [key, map[key]])));
  } else if (action.type === 'remove') next = deleteIn(next, [...path, action.name]);
  else next = setIn(next, [...path, action.name], action.value);
  return next;
}
