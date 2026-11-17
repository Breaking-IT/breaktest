// The engine's regular expressions read in JavaScript, for previews in Studio.
//
// The engine compiles a pattern with Rust's `regex` crate, or with `fancy-regex` for
// look-around and back-references, after escaping what Perl and Java read as literal
// characters (`bt_plan::pattern::escape_literals`). JavaScript's `RegExp` reads most of that
// syntax alike; `engineRegex` rewrites the rest so a preview finds what the engine finds:
//
// - leading inline flags `(?i)`, `(?m)`, `(?s)` become the same behaviour in JavaScript;
// - `^`, `$` (with and without `m`), `.`, `\A`, `\z` are written out so they mean exactly
//   what they mean in Rust (Rust's `.` and multi-line `$` stop only at `\n`; JavaScript's also
//   at `\r`, U+2028 and U+2029);
// - `\d` and `\w` are Unicode in Rust and ASCII in JavaScript: they become `\p{Nd}` and the
//   Unicode word class;
// - `(?P<name>…)`, `(?P=name)`, `\Q…\E`, `\x{…}`, `\pL`, `\h`, `\e`, `\a`, `\<`, `\>`, a `{`
//   that is not a repetition, a `-` after a class escape and a `[` inside brackets are read as
//   the engine reads them.
//
// What stays different is said in `notes` (shown under the preview), or, when the preview
// cannot run the pattern at all, in `unsupported`: verbose mode `(?x)`, swap-greed `(?U)`,
// atomic groups and possessive quantifiers (the engine has them through fancy-regex), set
// operations in classes (`&&`, `--`, `~~`), `\b` and negated classes `\W`, `\D` inside brackets
// on non-ASCII text, and look-behind of varying length (JavaScript accepts it, the engine
// does not).

export type EngineRegex = {
  /** Compiled with the `u` and `d` flags (and `i` when the pattern asks for it). */
  regex: RegExp | null;
  /** Capture groups, the whole match not counted. */
  groups: number;
  notes: string[];
  /** Why the pattern is not previewed, when it is not (it may still be valid for the engine). */
  unsupported: string | null;
  /** The pattern is invalid. */
  error: string | null;
  /** The pattern holds `${…}`: it is filled in at run time. */
  dynamic: boolean;
};

const WORD = "\\p{Alphabetic}\\p{M}\\p{Nd}\\p{Pc}\\p{Join_Control}";
const POSIX: Record<string, string> = {
  alnum: "0-9A-Za-z", alpha: "A-Za-z", ascii: "\\x00-\\x7F", blank: "\\t ", cntrl: "\\x00-\\x1F\\x7F", digit: "0-9",
  graph: "!-~", lower: "a-z", print: " -~", punct: "!-\\/:-@\\[-`{-~", space: "\\t\\n\\v\\f\\r ", upper: "A-Z", word: "0-9A-Za-z_", xdigit: "0-9A-Fa-f",
};
/** Characters that JavaScript's `u` mode allows escaped outside brackets. */
const SYNTAX = /[\^$\\.*+?()[\]{}|/]/;
const literal = (c: string) => (SYNTAX.test(c) ? `\\${c}` : c);
const classLiteral = (c: string) => (/[\\\]\[^-]/.test(c) ? `\\${c}` : c);

/** The pattern rewritten for JavaScript; see the module comment. */
export function translateRegex(pattern: string): { source: string; flags: string; notes: string[]; unsupported: string | null } {
  const notes: string[] = [];
  let unsupported: string | null = null;
  const stop = (why: string) => { unsupported ??= why; };
  let ci = false, multi = false, dotAll = false, rest = pattern;
  for (let m = /^\(\?([a-zA-Z]+)\)/.exec(rest); m; m = /^\(\?([a-zA-Z]+)\)/.exec(rest)) {
    for (const flag of m[1]) {
      if (flag === "i") ci = true;
      else if (flag === "m") multi = true;
      else if (flag === "s") dotAll = true;
      else if (flag === "x") stop("Verbose mode `(?x)` is not previewed.");
      else if (flag === "U") stop("Swap-greed mode `(?U)` is not previewed.");
      else if (flag === "R") notes.push("`(?R)` (CRLF mode) is read as plain multi-line mode in the preview.");
      else stop(`The flag \`${flag}\` is not previewed.`);
    }
    rest = rest.slice(m[0].length);
  }
  const chars = [...rest];
  let out = "", i = 0, quantifiable = false, lastQuantifier = false;
  let inClass = false, classStart = 0, afterClassEscape = false;
  const emit = (text: string, canRepeat: boolean) => { out += text; quantifiable = canRepeat; lastQuantifier = false; };
  while (i < chars.length) {
    const c = chars[i];
    if (inClass) {
      if (c === "]" && i > classStart) { out += "]"; inClass = false; i++; quantifiable = true; lastQuantifier = false; continue; }
      if (c === "[" && chars[i + 1] === ":") {
        const tail = chars.slice(i + 2).join(""), close = tail.indexOf(":]");
        const name = close >= 0 ? tail.slice(0, close) : "";
        const negated = name.startsWith("^");
        const set = POSIX[negated ? name.slice(1) : name];
        if (set && !negated) { out += set; i += name.length + 4; afterClassEscape = false; continue; }
        stop("POSIX classes like `[[:^alpha:]]` are not previewed.");
      }
      if (c === "[") { out += "\\["; i++; afterClassEscape = false; continue; }
      if ((c === "&" || c === "~" || c === "-") && chars[i + 1] === c && i > classStart) { stop("Set operations in brackets (`&&`, `--`, `~~`) are not previewed."); }
      if (c === "-" && afterClassEscape) { out += "\\-"; i++; afterClassEscape = false; continue; }
      if (c === "\\") {
        const n = chars[i + 1];
        if (n === undefined) { out += "\\\\"; i++; continue; }
        if (n === "d") { out += "\\p{Nd}"; i += 2; afterClassEscape = true; continue; }
        if (n === "w") { out += WORD; i += 2; afterClassEscape = true; continue; }
        if (n === "D" || n === "W") { notes.push(`\`\\${n}\` inside brackets is ASCII in the preview and Unicode in the engine.`); out += `\\${n}`; i += 2; afterClassEscape = true; continue; }
        if (n === "s" || n === "S") { out += `\\${n}`; i += 2; afterClassEscape = true; continue; }
        if (n === "h") { out += "0-9A-Fa-f"; i += 2; afterClassEscape = true; continue; }
        if ((n === "p" || n === "P") && chars[i + 2] !== "{" && chars[i + 2]) { out += `\\${n}{${chars[i + 2]}}`; i += 3; afterClassEscape = true; continue; }
        if (n === "x" && chars[i + 2] === "{") { const close = chars.indexOf("}", i + 3); out += `\\u{${chars.slice(i + 3, close).join("")}}`; i = close + 1; continue; }
        if (n === "e") { out += "\\x1B"; i += 2; continue; }
        if (n === "a") { out += "\\x07"; i += 2; continue; }
        if (/[A-Za-z0-9]/.test(n)) { out += `\\${n}`; i += 2; afterClassEscape = /[pP]/.test(n); continue; }
        out += classLiteral(n); i += 2; afterClassEscape = false; continue;
      }
      out += c; i++; afterClassEscape = false; continue;
    }
    if (c === "\\") {
      const n = chars[i + 1];
      if (n === undefined) { emit("\\\\", true); i++; continue; }
      if (n === "Q") {
        let end = i + 2;
        while (end < chars.length && !(chars[end] === "\\" && chars[end + 1] === "E")) end++;
        emit(chars.slice(i + 2, end).map(literal).join(""), true); i = end + 2; continue;
      }
      if (n === "A") { emit("(?<![\\s\\S])", false); i += 2; continue; }
      if (n === "z") { emit("(?![\\s\\S])", false); i += 2; continue; }
      if (n === "d") { emit("\\p{Nd}", true); i += 2; continue; }
      if (n === "D") { emit("\\P{Nd}", true); i += 2; continue; }
      if (n === "w") { emit(`[${WORD}]`, true); i += 2; continue; }
      if (n === "W") { emit(`[^${WORD}]`, true); i += 2; continue; }
      if (n === "h") { emit("[0-9A-Fa-f]", true); i += 2; continue; }
      if (n === "H") { emit("[^0-9A-Fa-f]", true); i += 2; continue; }
      if (n === "b" || n === "B") { out += `\\${n}`; quantifiable = false; i += 2; if (!notes.includes("b")) notes.push("b"); continue; }
      if (n === "<" || n === ">") { emit(n, true); i += 2; continue; }
      if (n === "e") { emit("\\x1B", true); i += 2; continue; }
      if (n === "a") { emit("\\x07", true); i += 2; continue; }
      if ((n === "p" || n === "P") && chars[i + 2] !== "{" && chars[i + 2]) { emit(`\\${n}{${chars[i + 2]}}`, true); i += 3; continue; }
      if (n === "x" && chars[i + 2] === "{") { const close = chars.indexOf("}", i + 3); emit(`\\u{${chars.slice(i + 3, close).join("")}}`, true); i = close + 1; continue; }
      if ((n === "p" || n === "P") && chars[i + 2] === "{") { const close = chars.indexOf("}", i + 3); emit(chars.slice(i, close + 1).join(""), true); i = close + 1; continue; }
      if (/[A-Za-z0-9]/.test(n)) { emit(`\\${n}`, true); i += 2; continue; }
      emit(literal(n), true); i += 2; continue;
    }
    if (c === "[") {
      out += "["; i++; inClass = true; afterClassEscape = false;
      if (chars[i] === "^") { out += "^"; i++; }
      classStart = i;
      // A `]` first in brackets is a literal one.
      if (chars[i] === "]") { out += "\\]"; i++; classStart = i - 1; }
      continue;
    }
    if (c === "(") {
      const ahead = chars.slice(i, i + 4).join("");
      if (ahead.startsWith("(?P<")) { out += "(?<"; i += 4; quantifiable = false; continue; }
      if (ahead.startsWith("(?P=")) { const close = chars.indexOf(")", i); emit(`\\k<${chars.slice(i + 4, close).join("")}>`, true); i = close + 1; continue; }
      if (ahead.startsWith("(?#")) { const close = chars.indexOf(")", i); i = close < 0 ? chars.length : close + 1; continue; }
      if (ahead.startsWith("(?>")) stop("Atomic groups `(?>…)` are not previewed.");
      if (ahead.startsWith("(?<=") || ahead.startsWith("(?<!")) { if (!notes.some((n) => n.startsWith("Look-behind"))) notes.push("Look-behind must have a fixed length in the engine; the preview accepts any length."); }
      out += "("; i++; quantifiable = false; lastQuantifier = false; continue;
    }
    if (c === ")") { emit(")", true); i++; continue; }
    if (c === "{") {
      const m = /^\{(\d+)(,(\d*))?\}/.exec(chars.slice(i, i + 24).join(""));
      if (m && quantifiable) { out += m[0]; i += m[0].length; quantifiable = false; lastQuantifier = true; continue; }
      emit("\\{", true); i++; continue;
    }
    if (c === "}") { emit("\\}", true); i++; continue; }
    if (c === "*" || c === "+" || c === "?") {
      if (lastQuantifier && c === "+") stop("Possessive quantifiers (`*+`, `++`, `?+`) are not previewed.");
      if (lastQuantifier && c === "?") { out += "?"; i++; lastQuantifier = false; continue; }
      out += c; i++; quantifiable = false; lastQuantifier = true; continue;
    }
    if (c === ".") { emit(dotAll ? "[\\s\\S]" : "[^\\n]", true); i++; continue; }
    if (c === "^") { emit(multi ? "(?<![^\\n])" : "(?<![\\s\\S])", false); i++; continue; }
    if (c === "$") { emit(multi ? "(?![^\\n])" : "(?![\\s\\S])", false); i++; continue; }
    emit(c === "/" ? "/" : c, true); i++;
  }
  return { source: out, flags: ci ? "iu" : "u", notes, unsupported };
}

const NON_ASCII_WORD = /[^\x00-\x7f]/;

/** A pattern of the engine compiled for a preview of `text`. */
export function engineRegex(pattern: string, text = ""): EngineRegex {
  if (pattern.includes("${")) return { regex: null, groups: 0, notes: [], unsupported: "The pattern holds `${…}`: it is filled in when the test runs.", error: null, dynamic: true };
  const { source, flags, notes, unsupported } = translateRegex(pattern);
  const shown = notes.filter((note) => note !== "b");
  if (notes.includes("b") && NON_ASCII_WORD.test(text)) shown.push("`\\b` is ASCII in the preview and Unicode in the engine; with non-ASCII text the result may differ.");
  if (unsupported) return { regex: null, groups: 0, notes: shown, unsupported, error: null, dynamic: false };
  try {
    const regex = new RegExp(source, `${flags}gd`);
    const groups = new RegExp(`${source}|`, flags).exec("")!.length - 1;
    return { regex, groups, notes: shown, unsupported: null, error: null, dynamic: false };
  } catch (error) {
    const reason = String(error instanceof Error ? error.message : error).replace(/^Invalid regular expression: \/.*\/[a-z]*: /, "");
    // Inline flags inside the pattern and named Unicode scripts are where JavaScript is stricter.
    if (/\(\?[a-zA-Z-]+[:)]/.test(pattern) || /\\[pP]\{/.test(pattern)) return { regex: null, groups: 0, notes: shown, unsupported: `The preview cannot read this pattern (${reason}); the engine may.`, error: null, dynamic: false };
    return { regex: null, groups: 0, notes: shown, unsupported: null, error: reason, dynamic: false };
  }
}

/** Every match of `regex` in `text` (at most `limit`), with its groups and where they are. */
export function allMatches(regex: RegExp, text: string, limit = 1000): RegExpExecArray[] {
  const out: RegExpExecArray[] = [];
  regex.lastIndex = 0;
  for (let match = regex.exec(text); match && out.length < limit; match = regex.exec(text)) {
    out.push(match);
    if (match[0] === "") regex.lastIndex += (text.codePointAt(regex.lastIndex) ?? 0) > 0xffff ? 2 : 1;
  }
  regex.lastIndex = 0;
  return out;
}
