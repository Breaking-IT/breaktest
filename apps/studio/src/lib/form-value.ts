// The form model (the step, test, profile or header set as data, typescript-forms.ts) is plain
// JSON. Forms change it only through these helpers, which never change a value in place: each
// returns a new value that shares what did not change, or the same value when nothing changed.
// Keys keep their order: a replaced or renamed key stays where it was and a new key goes last
// (key-order.ts places the keys a person would write elsewhere).

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
export type Key = string | number;
export type Path = readonly Key[];
type Collection = Json[] | { [key: string]: Json };

export const isObject = (value: unknown): value is { [key: string]: Json } => value !== null && typeof value === "object" && !Array.isArray(value);
const isCollection = (value: unknown): value is Collection => value !== null && typeof value === "object";
const has = (object: object, key: string) => Object.prototype.hasOwnProperty.call(object, key);
/** A list index: a whole number that is not negative, also written as text (`"0"`). */
const indexOf = (key: Key): number | null => {
  const index = typeof key === "string" && key ? Number(key) : key;
  return typeof index === "number" && Number.isInteger(index) && index >= 0 ? index : null;
};
/** An object of entries, in their order; a key such as `__proto__` stays a key. */
const objectOf = (entries: [string, Json][]): { [key: string]: Json } => Object.fromEntries(entries);

/** A value as data, the way it is written as JSON: members that are undefined are left out,
 *  list items that are undefined are null, and undefined itself is null. */
export function plain(value: unknown): Json {
  if (value === undefined) return null;
  if (Array.isArray(value)) return value.map((item) => plain(item));
  if (value !== null && typeof value === "object") return objectOf(Object.entries(value).filter(([, v]) => v !== undefined).map(([k, v]) => [k, plain(v)]));
  return value as Json;
}

/** The value at `path`, or undefined when there is none. */
export function getIn(value: unknown, path: Path): Json | undefined {
  let at: unknown = value;
  for (const key of path) {
    if (Array.isArray(at)) { const index = indexOf(key); if (index === null || index >= at.length) return undefined; at = at[index]; }
    else if (isObject(at)) { if (!has(at, String(key))) return undefined; at = at[String(key)]; }
    else return undefined;
  }
  return at as Json | undefined;
}
export const hasIn = (value: unknown, path: Path): boolean => getIn(value, path) !== undefined;

/** The collection with `key` set to `child`: a key that is there keeps its place, a new key goes last. */
function withChild(collection: Collection, key: Key, child: Json): Collection {
  if (Array.isArray(collection)) {
    const index = indexOf(key);
    if (index === null) throw new Error(`Expected a valid index, not ${key}.`);
    const copy = collection.slice();
    while (copy.length < index) copy.push(null);
    copy[index] = child;
    return copy;
  }
  const name = String(key);
  if (has(collection, name)) return objectOf(Object.entries(collection).map(([k, v]) => [k, k === name ? child : v]));
  return objectOf([...Object.entries(collection), [name, child]]);
}

/** New collections holding `value` at `path`: a list for an index, else an object. */
function fromPath(path: Path, value: Json): Json {
  let made = value;
  for (let i = path.length - 1; i >= 0; i--) {
    const index = typeof path[i] === "number" ? indexOf(path[i]) : null;
    made = index === null ? objectOf([[String(path[i]), made]]) : withChild([], index, made);
  }
  return made;
}

/** `value` with `next` at `path`. Missing objects and lists on the way are made (a number makes a
 *  list); a value on the way that is not an object or a list is an error. */
export function setIn(value: unknown, path: Path, next: unknown): Json {
  return put(value, path, plain(next), []);
}
function put(value: unknown, path: Path, next: Json, done: Key[]): Json {
  if (!path.length) return next;
  if (value === undefined || value === null) {
    if (done.length) throw new Error(`Expected a collection at ${done.join(".")}.`);
    return fromPath(path, next);
  }
  if (!isCollection(value)) throw new Error(`Expected a collection at ${done.join(".") || "the top"}.`);
  const [key, ...rest] = path;
  if (!rest.length) return withChild(value, key, next);
  const child = getIn(value, [key]);
  return withChild(value, key, child === undefined ? fromPath(rest, next) : put(child, rest, next, [...done, key]));
}

/** `value` without what is at `path`; a list closes the gap. Nothing to take out is no change. */
export function deleteIn<T>(value: T, path: Path): T {
  if (!path.length || !isCollection(value)) return value;
  const [key, ...rest] = path;
  if (Array.isArray(value)) {
    const index = indexOf(key);
    if (index === null || index >= value.length) return value;
    if (!rest.length) return value.filter((_, i) => i !== index) as T;
    const child = deleteIn(value[index], rest);
    return child === value[index] ? value : withChild(value, index, child) as T;
  }
  const name = String(key);
  if (!has(value, name)) return value;
  const object = value as { [key: string]: Json };
  if (!rest.length) return objectOf(Object.entries(object).filter(([k]) => k !== name)) as T;
  const child = deleteIn(object[name], rest);
  return child === object[name] ? value : withChild(object, name, child) as T;
}

/** `value` with the key `from` of the object at `path` named `to`, in the same place. A name that
 *  is taken already is an error; an object without `from` is no change. */
export function renameIn(value: unknown, path: Path, from: string, to: string): Json {
  const object = getIn(value, path);
  if (!isObject(object) || !has(object, from) || from === to) return value as Json;
  if (has(object, to)) throw new Error("That name already exists.");
  return put(value, path, objectOf(Object.entries(object).map(([k, v]) => [k === from ? to : k, v])), []);
}

/** `value` with `item` added at the end of the list at `path`; a list of it when there is none. */
export function addIn(value: unknown, path: Path, item: unknown): Json {
  const list = getIn(value, path);
  return Array.isArray(list) ? setIn(value, [...path, list.length], item) : setIn(value, path, [item]);
}

/** `value` with the item at `from` of the list at `path` moved to `to` (clamped to the list). */
export function moveIn(value: unknown, path: Path, from: number, to: number): Json {
  const list = getIn(value, path);
  if (!Array.isArray(list) || from < 0 || from >= list.length) return value as Json;
  const copy = list.slice(), [item] = copy.splice(from, 1);
  copy.splice(to, 0, item);
  return put(value, path, copy, []);
}

/** An empty object or list. */
export const isEmpty = (value: unknown): boolean => Array.isArray(value) ? !value.length : isObject(value) && !Object.keys(value).length;
