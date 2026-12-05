const escapeRegex = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

const uuid = /[0-9A-Fa-f]{8}-(?:[0-9A-Fa-f]{4}-){3}[0-9A-Fa-f]{12}/;
const dynamicParts = new RegExp(
  `(?<![A-Za-z0-9])(?<uuid>${uuid.source})(?![A-Za-z0-9])|(?<=/)(?<id>[0-9]+)(?=[/.]|$)|(?<=[.-])(?<asset>[A-Za-z0-9]{8,64})(?=\\.(?:m?js|cjs|css)$)`,
  "g",
);

/** Only the suggested pattern generalizes. Everything around a recognized value stays literal. */
export function suggestSamplerRewrite(name: string) {
  let pattern = "^", replacement = "", end = 0;
  for (const match of name.matchAll(dynamicParts)) {
    const token = match[0];
    let expression: string, label: string;
    if (match.groups?.uuid) {
      expression = uuid.source;
      label = "{uuid}";
    } else if (match.groups?.id) {
      expression = "[0-9]+";
      label = "{id}";
    } else {
      if (!/[0-9]/.test(token) || !/[a-z]/i.test(token)) continue;
      const alphabet = /^[A-Fa-f0-9]+$/.test(token) ? "[A-Fa-f0-9]" : /^[A-Z0-9]+$/.test(token) ? "[A-Z0-9]" : "";
      if (!alphabet) continue;
      expression = alphabet + "{" + token.length + "}";
      label = "{hash}";
    }
    const literal = name.slice(end, match.index);
    pattern += escapeRegex(literal) + expression;
    replacement += literal + label;
    end = match.index + token.length;
  }
  const tail = name.slice(end);
  return { pattern: pattern + escapeRegex(tail) + "$", replacement: replacement + tail };
}
