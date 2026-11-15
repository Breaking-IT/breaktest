// The Run button: what it says when there is nothing to run, and how its list of tests
// moves with the keyboard.

/** Why Run starts nothing when the plan lists no tests: a plan that cannot be read lists none
 * either, and then the errors are what to fix, not a missing test. */
export function runBlockedMessage(errors: number): string {
  if (errors) return `The plan has ${errors} error${errors === 1 ? "" : "s"}; fix ${errors === 1 ? "it" : "them"} to see and run its tests`;
  return "Add a test to run: Tests › +";
}

/** The item of a menu of `count` items a key moves to from `current`: arrows step and wrap,
 * Home and End go to the ends. Null for keys that do not move. */
export function menuMove(current: number, key: string, count: number): number | null {
  if (count <= 0) return null;
  const at = current < 0 || current >= count ? -1 : current;
  if (key === "ArrowDown") return at < 0 ? 0 : (at + 1) % count;
  if (key === "ArrowUp") return at < 0 ? count - 1 : (at - 1 + count) % count;
  if (key === "Home" || key === "PageUp") return 0;
  if (key === "End" || key === "PageDown") return count - 1;
  return null;
}
