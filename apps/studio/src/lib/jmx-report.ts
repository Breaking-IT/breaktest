// The report of a JMX opened in the Studio: notes grouped by what they say, and the step in
// the converted plan that each note is about.

import type { ImportNote, OutlineNode } from "./backend";

export type NoteGroup = { element: string; reason: string; notes: ImportNote[] };

/** Notes with the same element type and reason together, the largest group first. */
export function groupNotes(notes: ImportNote[]): NoteGroup[] {
  const groups = new Map<string, NoteGroup>();
  for (const note of notes) {
    const key = `${note.element}\u0000${note.reason}`;
    const group = groups.get(key) ?? { element: note.element, reason: note.reason, notes: [] };
    group.notes.push(note);
    groups.set(key, group);
  }
  return [...groups.values()].sort((a, b) => b.notes.length - a.notes.length);
}

/** The names in a note's path below the test plan: thread group, controllers, sampler, element. */
export function noteNames(path: string): string[] {
  return path.split(" / ").slice(1).filter((name) => name.trim() !== "");
}

/**
 * The outline node a note is about. JMeter names become step labels, so the deepest name
 * that labels a step wins (an assertion's own name usually does not, its sampler's does).
 * When several steps carry that label, the one inside the most of the note's other names
 * is taken.
 */
export function noteTarget(outline: OutlineNode[], path: string): OutlineNode | null {
  const names = noteNames(path);
  const all: { node: OutlineNode; trail: string[] }[] = [];
  const walk = (nodes: OutlineNode[], trail: string[]) => {
    for (const node of nodes) {
      all.push({ node, trail });
      walk(node.children, [...trail, node.label]);
    }
  };
  walk(outline, []);
  for (let i = names.length - 1; i >= 0; i--) {
    const candidates = all.filter(({ node }) => node.label === names[i]);
    if (candidates.length === 0) continue;
    const above = new Set(names.slice(0, i));
    const score = (trail: string[]) => trail.filter((label) => above.has(label)).length;
    return candidates.reduce((best, next) => (score(next.trail) > score(best.trail) ? next : best)).node;
  }
  return null;
}
