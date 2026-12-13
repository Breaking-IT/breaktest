import type { Diagnostic } from "./backend.ts";

// Include the location so ignoring one occurrence does not hide matching messages elsewhere.
export const problemKey = (problem: Diagnostic) => JSON.stringify([
  problem.file, problem.line, problem.column, problem.path, problem.severity, problem.code, problem.code === "slow-extractor" ? null : problem.message,
]);

function storageKey(project: string) {
  return `bt-ignored-problems:${project}`;
}

export function readIgnoredProblems(project: string): string[] {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(storageKey(project)) ?? "[]");
    return Array.isArray(stored) ? stored.filter(item => typeof item === "string") : [];
  } catch { return []; }
}

export function storeIgnoredProblems(project: string, keys: string[]) {
  try {
    if (keys.length) localStorage.setItem(storageKey(project), JSON.stringify(keys));
    else localStorage.removeItem(storageKey(project));
  } catch { /* Ignoring a problem still works for the open project. */ }
}
