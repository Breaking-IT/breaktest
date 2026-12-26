// Writers keep the keys of a plan in a fixed order, so a key the UI adds lands where a person
// (or an importer) would have written it rather than at the end of its mapping.
import { getIn, isObject, plain, setIn, type Json, type Path } from "./form-value.ts";

const orders: [RegExp, string[]][] = [
  [/^tests\/[^/]+$/, ["duration", "maxUsers", "profile", "order", "saveFailedResponseBodies", "setup", "teardown", "flows"]],
  [/^tests\/[^/]+\/flows\/\d+$/, ["flow", "name", "profile", "model", "stages", "loops", "duration", "pacing", "arrivals", "maxUsers", "maxIterations", "newUserEachIteration"]],
  [/^profiles\/[^/]+$/, ["default", "http", "headers", "cookies", "scripts", "variables", "files"]],
  [/^(flows\/[^/]+)?$/, ["name", "profile", "onError", "overrides", "script"]],
];

/** The order of the keys of the mapping at `path`, when it is one writers keep in order. A
 * flow in a project is a whole file: its path is empty. */
export function orderOf(path: Path): string[] | undefined {
  const at = path.join("/");
  return orders.find(([pattern]) => pattern.test(at))?.[1];
}

/** `data` with `key` set in the mapping at `path`; a new key goes before the first key that
 * follows it. */
export function placeKey(data: unknown, path: Path, key: string, value: unknown): Json {
  const map = getIn(data, path);
  const order = orderOf(path);
  if (!isObject(map) || Object.prototype.hasOwnProperty.call(map, key) || !order || !order.includes(key)) return setIn(data, [...path, key], value);
  const rank = order.indexOf(key);
  const entries = Object.entries(map);
  const at = entries.findIndex(([other]) => order.indexOf(other) > rank);
  entries.splice(at < 0 ? entries.length : at, 0, [key, plain(value)]);
  return setIn(data, path, Object.fromEntries(entries));
}
