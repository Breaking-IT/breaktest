import type { Sample } from "./backend";

export const rewriteSettingsKey = Symbol("project sampler name rewrites");
export type ProjectRewriteSettings = {
  readonly text: string | undefined;
  readonly samples: (Sample | { flow: string })[];
  edit: (next: string) => void;
};

const escapeRegex = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

const uuid = /[0-9A-Fa-f]{8}-(?:[0-9A-Fa-f]{4}-){3}[0-9A-Fa-f]{12}/;
const dynamicParts = new RegExp(
  `(?<![A-Za-z0-9])(?<uuid>${uuid.source})(?![A-Za-z0-9])|(?<=/)(?<id>[0-9]+)(?=[/.]|$)|(?<=[.-])(?<asset>[A-Za-z0-9]{8,64})(?=\\.(?:m?js|cjs|css)$)`,
  "g",
);

// Nuxt bundles can use eight URL-safe characters, including "_" inside the hash.
const nuxtParts = new RegExp(
  `(?<=[/_.-])(?![0-9]{8}\\.)(?<nuxt>[A-Za-z0-9_-]{8})(?=\\.(?:m?js|cjs|css)$)|${dynamicParts.source}`, "g",
);

/** Only the suggested pattern generalizes. Everything around a recognized value stays literal. */
export function suggestSamplerRewrite(name: string) {
  let pattern = "^", replacement = "", end = 0;
  const parts = name.includes("/_nuxt/") ? nuxtParts : dynamicParts;
  for (const match of name.matchAll(parts)) {
    const token = match[0];
    let expression: string, label: string;
    if (match.groups?.uuid) {
      expression = uuid.source;
      label = "{uuid}";
    } else if (match.groups?.nuxt) {
      // A mix of cases or letters and digits distinguishes hashes from names like "settings".
      const mixedCase = /[a-z]/.test(token) && /[A-Z]/.test(token);
      const alphanumeric = /[a-z]/i.test(token) && /[0-9]/.test(token);
      if (!mixedCase && !alphanumeric) continue;
      expression = "[A-Za-z0-9_-]{8}";
      label = "{hash}";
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

/** Rank browser requests by the number of distinct sampler names a rule could group.
 * A versioned asset or UUID can change between runs even if it appeared only once. */
export function browserRewriteSuggestions(samples: readonly ({ kind: string; name: string; resourceType?: string | null } | { flow: string })[]) {
  const names = new Map<string, number>();
  samples.forEach((row, index) => {
    if (!("flow" in row) && row.kind === "request" && row.resourceType && !names.has(row.name)) {
      names.set(row.name, index);
    }
  });
  const groups = new Map<string, { index: number; replacement: string; distinct: number; strong: boolean }>();
  for (const [name, index] of names) {
    const { pattern, replacement } = suggestSamplerRewrite(name);
    if (replacement === name) continue;
    const group = groups.get(pattern);
    if (group) group.distinct++;
    else groups.set(pattern, { index, replacement, distinct: 1, strong: /\{(?:uuid|hash)\}/.test(replacement) });
  }
  return [...groups.values()].filter(g => g.distinct > 1 || g.strong)
    .sort((a, b) => b.distinct - a.distinct || a.replacement.localeCompare(b.replacement));
}
