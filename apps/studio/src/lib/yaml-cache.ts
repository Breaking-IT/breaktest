// One parse per text: the inspector and its forms all read the same form model (the step as
// data, typescript-forms.ts). The last few texts' documents are kept here and shared.
import { parseDocument, type Document } from "yaml";
import { timed } from "./perf.ts";

const KEEP = 4;
const cache = new Map<string, Document.Parsed>();

/** The parsed document of `text`, shared: callers must not change it (they parse their own copy). */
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

/** Forgets every document (tests). */
export function clearParsed(): void {
  cache.clear();
}
