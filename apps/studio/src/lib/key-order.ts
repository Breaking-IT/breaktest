// Writers keep the keys of a plan in a fixed order, so a key the UI adds lands where a person
// (or an importer) would have written it rather than at the end of its mapping.
import { isMap, type Document } from "yaml";

const orders: [RegExp, string[]][] = [
  [/^tests\/[^/]+$/, ["duration", "profile", "order", "setup", "teardown", "flows"]],
  [/^tests\/[^/]+\/flows\/\d+$/, ["flow", "name", "model", "startAfter", "stages", "loops", "duration", "pacing", "arrivals", "maxUsers", "newUserEachIteration", "maxRate", "rateScope"]],
  [/^profiles\/[^/]+$/, ["default", "http", "headers", "cookies", "scripts", "variables", "files"]],
  [/^(flows\/[^/]+)?$/, ["name", "profile", "onError", "overrides", "setup", "steps", "teardown"]],
];

/** The order of the keys of the mapping at `path`, when it is one writers keep in order. A
 * flow in a project is a whole file: its path is empty. */
export function orderOf(path: (string | number)[]): string[] | undefined {
  const at = path.join("/");
  return orders.find(([pattern]) => pattern.test(at))?.[1];
}

/** Sets `key` in the mapping at `path`; a new key goes before the first key that follows it. */
export function placeKey(doc: Document, path: (string | number)[], key: string, value: unknown) {
  const map = path.length ? doc.getIn(path, true) : doc.contents;
  const order = orderOf(path);
  if (!isMap(map) || map.has(key) || !order || !order.includes(key)) { doc.setIn([...path, key], value); return; }
  const rank = order.indexOf(key);
  const at = map.items.findIndex((pair) => { const other = order.indexOf(String(pair.key)); return other > rank; });
  map.items.splice(at < 0 ? map.items.length : at, 0, doc.createPair(key, value));
}
