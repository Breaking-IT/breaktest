// The logic of the Dropdown component, kept apart from the DOM so it can be tested: which
// option a key moves to, what type-ahead finds, and where the list goes on screen.

export type DropdownOption = { value: string; label: string; hint?: string; disabled?: boolean; title?: string;
  /** Options next to each other with the same group get it as a heading. */
  group?: string };

export function filterOptions(options: DropdownOption[], query: string): DropdownOption[] {
  const needle = query.trim().toLocaleLowerCase();
  if (!needle) return options;
  return options.filter(option => option.label.toLocaleLowerCase().includes(needle)
    || (option.value && option.hint?.toLocaleLowerCase().includes(needle)));
}

/** What to suggest for a text: the names that start with it, then those that contain it. None
 * when the text already is the only one. */
export function suggestions(names: readonly string[], query: string): string[] {
  const needle = query.toLocaleLowerCase();
  const at = (name: string) => name.toLocaleLowerCase().indexOf(needle);
  const found = [...new Set(names)].filter((name) => at(name) >= 0);
  if (needle && found.length === 1 && found[0].toLocaleLowerCase() === needle) return [];
  return needle ? [...found.filter((name) => !at(name)), ...found.filter((name) => at(name))] : found;
}

const enabled = (options: DropdownOption[], i: number) => i >= 0 && i < options.length && !options[i].disabled;

/** The option a navigation key moves to from `from`, skipping disabled options; `from` when
 * there is nowhere to go. -1 (nothing active) moves to the first or last enabled option. */
export function moveIndex(options: DropdownOption[], from: number, key: string, page = 8): number {
  const first = options.findIndex((_, i) => enabled(options, i));
  if (first < 0) return -1;
  let last = options.length - 1;
  while (!enabled(options, last)) last--;
  const step = (start: number, delta: number, count: number) => {
    let at = start, found = start;
    for (let moved = 0; moved < count; ) {
      at += delta;
      if (at < 0 || at >= options.length) break;
      if (enabled(options, at)) { found = at; moved++; }
    }
    return found;
  };
  switch (key) {
    case "Home": return first;
    case "End": return last;
    case "ArrowDown": return from < 0 ? first : step(from, 1, 1);
    case "ArrowUp": return from < 0 ? last : step(from, -1, 1);
    case "PageDown": return from < 0 ? first : step(from, 1, page);
    case "PageUp": return from < 0 ? last : step(from, -1, page);
    default: return from;
  }
}

/** The option type-ahead picks for the typed `query`: the first enabled option after `from`
 * whose label starts with it, wrapping round. Typing one letter again and again cycles through
 * the options that start with that letter, as in a native list. -1 when nothing matches. */
export function typeahead(options: DropdownOption[], from: number, query: string): number {
  const q = query.toLocaleLowerCase();
  if (!q) return -1;
  const repeated = q.length > 1 && [...q].every((c) => c === q[0]);
  const needle = repeated ? q[0] : q;
  // A longer query keeps the current option when it still matches; a fresh letter moves on.
  const start = q.length > 1 && !repeated ? Math.max(from, 0) : from + 1;
  for (let n = 0; n < options.length; n++) {
    const i = (start + n + options.length) % options.length;
    if (enabled(options, i) && options[i].label.toLocaleLowerCase().startsWith(needle)) return i;
  }
  return -1;
}

/** Collects typed characters into a query until the typist pauses. */
export class TypeBuffer {
  private text = "";
  private at = 0;
  private pause: number;
  constructor(pause = 600) { this.pause = pause; }
  add(char: string, now = Date.now()): string {
    this.text = now - this.at > this.pause ? char : this.text + char;
    this.at = now;
    return this.text;
  }
  /** Whether typing is going on, so a space is part of the query rather than "choose". */
  active(now = Date.now()): boolean { return this.text !== "" && now - this.at <= this.pause; }
  clear() { this.text = ""; }
}

export type Rect = { top: number; bottom: number; left: number; width: number };
export type Placement = { top: number; left: number; minWidth: number; maxHeight: number; up: boolean };

/** Where the list goes: below the button, or above it when there is not room below and more
 * room above; never past the window edges. `wanted` is the list's natural height. */
export function placeList(anchor: Rect, wanted: number, listWidth: number, viewport: { width: number; height: number }, margin = 6, gap = 3, cap = 340): Placement {
  const below = viewport.height - anchor.bottom - gap - margin;
  const above = anchor.top - gap - margin;
  const want = Math.min(wanted, cap);
  const up = want > below && above > below;
  const maxHeight = Math.max(60, Math.min(want, up ? above : below));
  const height = Math.min(want, maxHeight);
  const top = up ? Math.max(margin, anchor.top - gap - height) : anchor.bottom + gap;
  const width = Math.max(listWidth, anchor.width);
  const left = Math.max(margin, Math.min(anchor.left, viewport.width - margin - width));
  return { top, left, minWidth: Math.min(anchor.width, viewport.width - 2 * margin), maxHeight, up };
}
