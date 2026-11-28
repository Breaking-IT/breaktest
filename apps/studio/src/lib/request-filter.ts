// What a browser flow's `block` and `ignore` patterns kept out of a validation's transaction:
// counts per pattern (the transaction event's `filtered`), never a row per request. Shown in
// the transaction heading's summary and tooltip and in the inspector's Metadata tab.

/** One pattern's count, in the order the settings list them: block patterns first. */
export type FilteredCount = { pattern: string; blocked: number; ignored: number };

/** The totals over every pattern. */
export function filteredTotals(counts: readonly FilteredCount[] | null | undefined): { blocked: number; ignored: number } {
  let blocked = 0, ignored = 0;
  for (const c of counts ?? []) { blocked += c.blocked; ignored += c.ignored; }
  return { blocked, ignored };
}

/** The heading's short summary: `2 blocked · 1 ignored`, or "" for none. */
export function filteredSummary(counts: readonly FilteredCount[] | null | undefined): string {
  const { blocked, ignored } = filteredTotals(counts);
  return [blocked && `${blocked} blocked`, ignored && `${ignored} ignored`].filter(Boolean).join(" · ");
}

/** One line per pattern for a tooltip: `Blocked 2 · *.doubleclick.net`. */
export function filteredLines(counts: readonly FilteredCount[] | null | undefined): string[] {
  const lines: string[] = [];
  for (const c of counts ?? []) {
    if (c.blocked) lines.push(`Blocked ${c.blocked} · ${c.pattern}`);
    if (c.ignored) lines.push(`Ignored ${c.ignored} · ${c.pattern}`);
  }
  return lines;
}
