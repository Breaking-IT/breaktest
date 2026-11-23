import type { RunRecord } from "./backend.ts";

export type RunSetup = { test: string; name: string; description: string };
const key = (project: string) => "bt-run-setup:" + project;

export async function readRunSetups(store: Pick<Storage, "getItem">, project: string, history: () => Promise<Pick<RunRecord, "test" | "name" | "description">[]>): Promise<RunSetup[]> {
  try {
    const saved = JSON.parse(store.getItem(key(project)) ?? "null");
    if (Array.isArray(saved) && saved.every(row => row && typeof row.test === "string" &&
        typeof row.name === "string" && typeof row.description === "string")) return saved;
  } catch { /* Existing projects can also recover their defaults from the results catalog. */ }

  const latest = new Map<string, RunSetup>();
  for (const run of await history().catch(() => [])) {
    // History is newest first. Each test keeps its own most recent values.
    if (run.test && !latest.has(run.test)) {
      latest.set(run.test, { test: run.test, name: run.name, description: run.description ?? "" });
    }
  }
  return [...latest.values()];
}

export function rememberRunSetup(store: Pick<Storage, "setItem">, project: string, previous: RunSetup[], run: RunSetup): RunSetup[] {
  const latest = [run, ...previous.filter(row => row.test !== run.test)];
  try { store.setItem(key(project), JSON.stringify(latest)); } catch { /* Keep the session defaults. */ }
  return latest;
}
