/** Native template functions. Insertion leaves the caret inside the argument list. */
export const templateFunctions = [
  ['random', 'min, max', 'Random integer, including both bounds'],
  ['randomString', 'length, chars?', 'Random text; optional alphabet'],
  ['uuid', '', 'Random UUID'], ['time', 'format?', 'Epoch milliseconds or a formatted date'],
  ['timeShift', 'format, shift, base?', 'Shift a date by an ISO duration'],
  ['epochMs', '', 'Unix time in milliseconds'], ['epochSeconds', '', 'Unix time in seconds'],
  ['urlEncode', 'text', 'Encode a URL form value'], ['urlDecode', 'text', 'Decode a URL form value'],
  ['base64', 'text', 'Encode text as Base64'], ['base64Decode', 'text', 'Decode Base64 text'],
  ['digest', 'algorithm, text', 'Hex digest: MD5, SHA-1, SHA-256, SHA-384 or SHA-512'],
  ['escapeHtml', 'text', 'Escape HTML entities'], ['unescapeHtml', 'text', 'Decode HTML entities'],
  ['char', 'code, ...', 'Unicode code points to text'], ['lower', 'text', 'Lowercase text'], ['upper', 'text', 'Uppercase text'],
  ['substring', 'text, from, to?', 'Slice text using zero-based character indexes'], ['replace', 'text, from, to', 'Replace literal text'],
  ['length', 'text', 'Character count'], ['sum', 'number, ...', 'Sum numbers'], ['pick', 'value, ...', 'Choose a value at random'],
  ['env', 'name, default?', 'Read an environment variable'], ['param', 'name, default?', 'Read a command-line parameter'],
  ['var', 'name, default?', 'Look up a computed variable name'], ['defined', 'name', 'Whether a variable exists'],
  ['iteration', '', 'Zero-based iteration'], ['user', '', 'One-based virtual user number'],
  ['store', 'name, value', 'Set a variable and return its value'],
].map(([name,args,description])=>({name,args,description,signature:`${name}(${args})`}));

export function templatePrefix(text: string): RegExpMatchArray | null {
  const match = text.match(/\$\{([\w.-]*)$/);
  if (!match) return null;
  let dollars = 0;
  for (let i = (match.index ?? 0) - 1; i >= 0 && text[i] === '$'; i--) dollars++;
  return dollars % 2 === 0 ? match : null;
}
