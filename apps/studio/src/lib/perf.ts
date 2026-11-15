// Performance marks for the studio's hot paths: `performance.getEntriesByType("measure")`
// in the devtools (or the browser preview) shows where an edit spends its time.

/** Runs `work` and records it as a `bt:<name>` measure. */
export function timed<T>(name: string, work: () => T): T {
  const start = performance.now();
  try { return work(); } finally { measure(name, start); }
}

/** Records the time since `start` (a `performance.now()`) as a `bt:<name>` measure. */
export function measure(name: string, start: number): void {
  try { performance.measure(`bt:${name}`, { start, end: performance.now() }); } catch { /* not supported */ }
}
