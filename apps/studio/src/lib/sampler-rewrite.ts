const escapeRegex = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Suggest a rule from one sample. Keep the filename stem, extension and hash width
 * specific so the author can judge the grouping before adding it. */
export function suggestSamplerRewrite(name: string) {
  const suffix = /[-.]([A-Za-z0-9]{8,64})(\.(?:m?js|cjs|css))$/.exec(name);
  const token = suffix?.[1] ?? "";
  let alphabet = "";
  if (/[0-9]/.test(token) && /[a-z]/i.test(token)) {
    if (/^[A-Fa-f0-9]+$/.test(token)) alphabet = "[A-Fa-f0-9]";
    else if (/^[A-Z0-9]+$/.test(token)) alphabet = "[A-Z0-9]";
  }
  const hasHash = suffix && alphabet;
  const prefix = hasHash ? name.slice(0, suffix.index + 1) : name;
  const parts = prefix.split(/(?<=\/)(\d+)(?=[/.]|$)/);
  let pattern = parts.map((p, i) => i % 2 ? "[0-9]+" : escapeRegex(p)).join("");
  let replacement = parts.map((p, i) => i % 2 ? "{id}" : p).join("");
  if (suffix && alphabet) {
    pattern += alphabet + "{" + token.length + "}" + escapeRegex(suffix[2]);
    replacement += "{hash}" + suffix[2];
  }
  return { pattern: "^" + pattern + "$", replacement };
}
