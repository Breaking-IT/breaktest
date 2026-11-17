// How every form writes its form model (the step as data, typescript-forms.ts) back to text: no
// line wrapping and flow collections as `{a: b}`, so an edit changes only what it edits.
import type { Document } from "yaml";

export const WRITE_OPTIONS = { lineWidth: 0, flowCollectionPadding: false } as const;

/** The text of a form model document, written the way every form edit writes it. */
export function writeYaml(doc: Document.Parsed | Document): string {
  return doc.toString(WRITE_OPTIONS);
}
