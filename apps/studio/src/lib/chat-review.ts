import { diffLines } from "./recorded.ts";

export type FileReview = { before: string | null; after: string | null };

function lines(text: string | null) {
  if (!text) return [];
  const result = text.split(/\r?\n/);
  if (result.at(-1) === "") result.pop();
  return result;
}

export function reviewDiff({ before, after }: FileReview) {
  const change = before === null ? "Added" : after === null ? "Deleted" : "Modified";
  const diff = diffLines(lines(before), lines(after), 1000);
  const added = diff.filter(line => line.op === "added").length;
  const removed = diff.filter(line => line.op === "removed").length;
  const notes: string[] = [];
  if (before !== null && after !== null) {
    if (before.endsWith("\n") !== after.endsWith("\n")) {
      notes.push(after.endsWith("\n") ? "Final newline added" : "Final newline removed");
    }
    if (before.includes("\r\n") !== after.includes("\r\n") || (!notes.length && !added && !removed && before !== after)) {
      notes.push("Line endings changed");
    }
  }
  return { change, diff, added, removed, notes };
}
