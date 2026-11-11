/** A compact changed region, preserving exact before/after text for review. */
export function proposalDiff(before: string, after: string) {
  const a = before.split("\n"), b = after.split("\n");
  let start = 0, endA = a.length, endB = b.length;
  while (start < endA && start < endB && a[start] === b[start]) start++;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) { endA--; endB--; }
  return { line: start + 1, before: a.slice(start, endA).join("\n"), after: b.slice(start, endB).join("\n"), unchanged: before === after };
}
