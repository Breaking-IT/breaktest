// The HAR import wizard's "Use variables for think time" option: when it applies, which
// names it uses, and what is wrong with them. The importer (bt-recorder's
// `check_think_variables`) checks the same things; this tells the user before Finish.
import type { HarDelay, ThinkVariables } from "./backend";

export const DEFAULT_THINK_NAMES: ThinkVariables = { min: "thinkMin", max: "thinkMax", fixed: "thinkTime" };

export type ThinkMode = HarDelay["mode"];

/** Whether the option is offered: only the modes with a pause of their own (not as recorded, not none). */
export function thinkOffered(mode: ThinkMode): boolean {
  return mode === "fixed" || mode === "random" || mode === "gaussian";
}

/** A variable name of the template language: letters, digits, `_`, and inside the name `-` and `.`; it starts with a letter or `_`. */
export function isVariableName(name: string): boolean {
  return /^[A-Za-z_][A-Za-z0-9_.-]*$/.test(name);
}

/** The names the importer gets: `null` when the option is off or the mode has no pause to set. */
export function thinkChoice(mode: ThinkMode, on: boolean, names: ThinkVariables): ThinkVariables | null {
  return on && thinkOffered(mode) ? { min: names.min.trim(), max: names.max.trim(), fixed: names.fixed.trim() } : null;
}

/** What stops the import, or an empty string: bad names, equal names, a range the wrong way round. */
export function thinkProblem(mode: ThinkMode, on: boolean, names: ThinkVariables): string {
  if (!on || !thinkOffered(mode)) return "";
  const check = (name: string, what: string) => (isVariableName(name.trim()) ? "" : `"${name.trim()}" cannot be the ${what} variable: start with a letter or _, then use letters, digits, _, - or .`);
  if (mode === "fixed") return check(names.fixed, "think time");
  if (mode === "random" || mode === "gaussian") {
    const bad = check(names.min, "minimum think time") || check(names.max, "maximum think time");
    if (bad) return bad;
    if (names.min.trim() === names.max.trim()) return "The minimum and maximum need different variable names.";
  }
  return "";
}
