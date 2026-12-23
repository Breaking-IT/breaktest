// The smallest single replacement that turns one text into another: what the editor applies
// when the text changes from outside (a form, the explorer), instead of replacing it all.

/** The editor's document has LF line endings whatever the file has. */
export const withLf = (text: string) => text.replace(/\r\n?/g, "\n");

/** Whether two texts of a file differ in no more than their line endings: editing and saving change those. */
export const sameText = (a: string | null, b: string | null) => a === b || (a !== null && b !== null && withLf(a) === withLf(b));

/** `{from, to, insert}` such that `before.slice(0, from) + insert + before.slice(to)` is
 * `after`; the unchanged start and end are as long as possible. */
export function textChange(before: string, after: string): { from: number; to: number; insert: string } {
  const max = Math.min(before.length, after.length);
  let start = 0;
  while (start < max && before.charCodeAt(start) === after.charCodeAt(start)) start++;
  let end = 0;
  while (end < max - start && before.charCodeAt(before.length - 1 - end) === after.charCodeAt(after.length - 1 - end)) end++;
  // Never split a surrogate pair.
  if (start > 0 && isHigh(before.charCodeAt(start - 1))) start--;
  if (end > 0 && isLow(before.charCodeAt(before.length - end))) end--;
  return { from: start, to: before.length - end, insert: after.slice(start, after.length - end) };
}

const isHigh = (code: number) => code >= 0xd800 && code <= 0xdbff;
const isLow = (code: number) => code >= 0xdc00 && code <= 0xdfff;
