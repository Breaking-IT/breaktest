// How every editor of the studio writes a YAML document back to text: no line wrapping and
// flow collections as plans write them (`{a: b}`, not `{ a: b }`), so an edit changes only
// what it edits.
import type { Document } from "yaml";

export const WRITE_OPTIONS = { lineWidth: 0, flowCollectionPadding: false } as const;

/** The text of a YAML document, written the way every studio edit writes it. */
export function writeYaml(doc: Document.Parsed | Document): string {
  return doc.toString(WRITE_OPTIONS);
}
