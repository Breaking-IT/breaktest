// File › Save As…: the open project saved into another folder, where Studio then continues, and
// what the Save As and Export pack sheets say about the project's saved runs. The copy itself is
// the shell's (save_as.rs): the editor's unsaved text goes into the new folder in place of the
// files it belongs to, and the folder the project is in stays as it is on disk.

import type { RunRecord } from "./backend.ts";

/** Whether `plan` is a project's configuration, with a folder of its own to copy, and not a
 *  plan in one file. */
export const isProjectPlan = (plan: string) => /(^|[\\/])breaktest\.config\.[cm]?[jt]s$/.test(plan);

/** The unsaved text of the open project by file path: the file in the editor (`path`, `text`)
 *  and the files that left it with changes (`others`). */
export function unsavedBuffers(path: string | null, text: string, savedText: string, others: Record<string, { text: string; saved: string }>): Record<string, string> {
  const buffers: Record<string, string> = {};
  for (const [file, other] of Object.entries(others)) if (other.text !== other.saved) buffers[file] = other.text;
  // The file in the editor is the one being edited, whatever was kept of it before.
  if (path !== null) {
    if (text !== savedText) buffers[path] = text;
    else delete buffers[path];
  }
  return buffers;
}

/** The saved runs of a project, for the question whether they go along: how many, and their
 *  size on disk when the listing gave it for every run. */
export type ResultsSummary = { runs: number; bytes: number | null };

export function resultsSummary(history: Pick<RunRecord, "sizeBytes">[]): ResultsSummary {
  const sized = history.every((run) => typeof run.sizeBytes === "number");
  return { runs: history.length, bytes: sized ? history.reduce((sum, run) => sum + (run.sizeBytes ?? 0), 0) : null };
}

/** A size as a person reads it: `940 KB`, `12.4 MB`, `3.2 GB`. */
export function sizeLabel(bytes: number): string {
  const units = ["KB", "MB", "GB", "TB"];
  let value = Math.max(bytes, 0) / 1024, unit = 0;
  while (value >= 1000 && unit < units.length - 1) { value /= 1024; unit++; }
  return `${value >= 100 || unit === 0 ? Math.max(1, Math.round(value)) : value.toFixed(1)} ${units[unit]}`;
}

/** `3 saved runs, 12.4 MB`; empty without runs. */
export function resultsLabel(summary: ResultsSummary): string {
  if (!summary.runs) return "";
  return `${summary.runs.toLocaleString("en-US")} saved run${summary.runs === 1 ? "" : "s"}${summary.bytes === null ? "" : `, ${sizeLabel(summary.bytes)}`}`;
}

/** The most a packed project holds, unpacked (bt-plan's archive.rs). */
export const PACK_LIMIT = 2 * 1024 ** 3;

/** Whether the saved runs alone are more than a pack holds. */
export const overPackLimit = (summary: ResultsSummary) => summary.bytes !== null && summary.bytes >= PACK_LIMIT;

/** The folder a path is in, as the path writes it: empty for a bare name, the root for a folder
 *  directly in it (`/shop`, `C:\shop`). */
export function parentFolder(path: string): string {
  const at = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  if (at < 0) return "";
  const parent = path.slice(0, at);
  return parent === "" || /^[A-Za-z]:$/.test(parent) ? path.slice(0, at + 1) : parent;
}

/** The name Save As proposes for the project of `folder`: the folder's own name with `-copy`,
 *  which is free beside it. */
export const copyName = (folder: string) => `${folder.split(/[\\/]/).filter(Boolean).pop() || "project"}-copy`;

const perProject = ["bt-run-setup:", "bt-validation-target:", "bt-validation-profile:", "bt-ignored-problems:"];
const thresholdRuns = "bt-threshold-runs:";

/** What Studio remembers per project (the run setups, the validation target, the ignored
 *  problems, the runs thresholds compare with) for the project saved from `from` as `to`, both
 *  the path of the project's configuration. What was remembered for `to` before is replaced:
 *  the project there now is this one. */
export function carryProjectSettings(store: Pick<Storage, "getItem" | "setItem" | "removeItem" | "key" | "length">, from: string, to: string) {
  if (from === to) return;
  for (const prefix of perProject) {
    const value = store.getItem(prefix + from);
    if (value === null) store.removeItem(prefix + to);
    else store.setItem(prefix + to, value);
  }
  const keys = Array.from({ length: store.length }, (_, index) => store.key(index)).filter((key): key is string => !!key?.startsWith(thresholdRuns));
  const of = (key: string): [string, string] | null => {
    try {
      const parsed: unknown = JSON.parse(key.slice(thresholdRuns.length));
      return Array.isArray(parsed) && typeof parsed[0] === "string" && typeof parsed[1] === "string" ? [parsed[0], parsed[1]] : null;
    } catch { return null; }
  };
  for (const key of keys) if (of(key)?.[0] === to) store.removeItem(key);
  for (const key of keys) {
    const named = of(key), value = store.getItem(key);
    if (named?.[0] === from && value !== null) store.setItem(thresholdRuns + JSON.stringify([to, named[1]]), value);
  }
}

/** What Save As wrote (save_as.rs): `config` is the project's configuration in the new folder,
 *  `runsLeftOut` the runs the engine was still writing. */
export type ProjectSavedAs = { config: string; files: number; bytes: number; runs: number; runsLeftOut: string[]; notes: string[] };

/** What to tell after a Save As that left something to know; empty when there is nothing. */
export function savedAsNotes(saved: ProjectSavedAs, includedResults: boolean): string[] {
  const notes: string[] = [];
  if (saved.runsLeftOut.length) notes.push(`${saved.runsLeftOut.length === 1 ? "A run" : `${saved.runsLeftOut.length} runs`} the engine was still writing ${saved.runsLeftOut.length === 1 ? "was" : "were"} left out: ${saved.runsLeftOut.join(", ")}.`);
  if (includedResults && saved.runs) notes.unshift(`${saved.runs.toLocaleString("en-US")} saved run${saved.runs === 1 ? "" : "s"} copied.`);
  return saved.runsLeftOut.length || saved.notes.length ? [...notes, ...saved.notes] : [];
}
