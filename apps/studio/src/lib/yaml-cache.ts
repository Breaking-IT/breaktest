// One parse per text: the inspector, its forms, the explorer's edits and the editor's project
// index all read the same YAML text, and a large plan takes a noticeable time to parse. The
// last few texts' documents are kept here and shared.
import { parseDocument, visit, type Document } from "yaml";
import { timed } from "./perf.ts";

const KEEP = 4;
const cache = new Map<string, Document.Parsed>();

/** The parsed document of `text`, shared: callers must not change it (see `editable`). */
export function parsed(text: string): Document.Parsed {
  let doc = cache.get(text);
  if (doc) {
    // Most recently used last.
    cache.delete(text);
  } else {
    doc = timed("parse", () => parseDocument(text));
    if (cache.size >= KEEP) cache.delete(cache.keys().next().value!);
  }
  cache.set(text, doc);
  return doc;
}

/** A document of `text` the caller may change. The shared one is handed over (and dropped from
 * the cache) rather than copied: copying a document costs about as much as parsing it, and an
 * edit replaces the text anyway. */
export function editable(text: string): Document.Parsed {
  const doc = cache.get(text);
  if (!doc) return timed("parse", () => parseDocument(text));
  cache.delete(text);
  return doc;
}

/** Whether a document uses aliases (`*name`), which an edit can put before their anchor. */
export function hasAliases(doc: Document): boolean {
  let found = false;
  visit(doc, { Alias() { found = true; return visit.BREAK; } });
  return found;
}

/** Forgets every document (tests). */
export function clearParsed(): void {
  cache.clear();
}
