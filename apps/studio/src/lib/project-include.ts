// A project's `include` list (breaktest.yaml): the files that belong to the project. Nothing
// is read that the list does not cover; see docs/PLAN-FORMAT-V3.md. The engine's
// crates/bt-plan/src/include.rs answers the same questions the same way.
import { isMap, isScalar, isSeq } from "yaml";
import { editable, parsed } from "./yaml-cache.ts";
import { writeYaml } from "./yaml-write.ts";

const clean = (path: string) => path.replace(/\\/g, "/").split("/").filter((part) => part && part !== ".").join("/");
const isYaml = (file: string) => /\.ya?ml$/i.test(file);

/** The `include` entries written in a manifest; none when it has no list or cannot be read. */
export function includeEntries(manifest: string): string[] {
  try {
    const list = parsed(manifest).get("include", true);
    return isSeq(list) ? list.items.flatMap((item) => isScalar(item) && typeof item.value === "string" ? [item.value] : []) : [];
  } catch { return []; }
}

/** Whether an include entry is a pattern (`flows/checkout-*.yaml`) or a folder written as one
 * (`flows/`): something that names no single file. */
export const isPatternOrFolder = (entry: string) => /[*?]/.test(entry) || /[\\/]$/.test(entry);

/** A glob on `/`-separated paths: `*` and `?` within one part, `**` across parts. */
function globMatches(pattern: string, path: string): boolean {
  const part = (p: string, name: string): boolean => {
    if (!p) return !name;
    if (p[0] === "*") return part(p.slice(1), name) || (!!name && part(p, name.slice(1)));
    return !!name && (p[0] === "?" || p[0] === name[0]) && part(p.slice(1), name.slice(1));
  };
  const parts = (ps: string[], names: string[]): boolean => {
    if (!ps.length) return !names.length;
    if (ps[0] === "**") return parts(ps.slice(1), names) || (names.length > 0 && parts(ps, names.slice(1)));
    return names.length > 0 && part(ps[0], names[0]) && parts(ps.slice(1), names.slice(1));
  };
  return parts(pattern.split("/"), path.split("/"));
}

/** Whether one of the entries includes `file` (relative to the manifest), going by the names:
 * a folder entry covers the YAML files directly in it. */
export function includeCovers(entries: string[], file: string): boolean {
  const name = clean(file), folder = name.includes("/") ? name.slice(0, name.lastIndexOf("/")) : "";
  return entries.some((raw) => {
    const entry = clean(raw);
    if (/[*?]/.test(entry)) return isYaml(name) && globMatches(entry, name);
    return entry === name || (isYaml(name) && entry === folder);
  });
}

/** The manifest text with `entry` added at the end of `include`; a manifest without the list
 * gets `include: [entry]` after its name and description. Comments and layout stay. */
export function addInclude(manifest: string, entry: string): string {
  const doc = editable(manifest);
  if (doc.errors.length || !isMap(doc.contents)) throw new Error(`breaktest.yaml cannot be read; add \`${entry}\` to its \`include\` list`);
  const list = doc.get("include", true);
  if (isSeq(list)) list.add(doc.createNode(entry));
  else if (doc.has("include") && list != null && !(isScalar(list) && list.value === null)) throw new Error(`\`include\` in breaktest.yaml is not a list; add \`${entry}\` to it`);
  else {
    const fresh = doc.createNode([entry], { flow: true });
    if (doc.has("include")) doc.set("include", fresh);
    else {
      const items = doc.contents.items, head = ["version", "name", "description"];
      let at = 0;
      items.forEach((pair, index) => { if (head.includes(String(isScalar(pair.key) ? pair.key.value : pair.key))) at = index + 1; });
      items.splice(at, 0, doc.createPair("include", fresh));
    }
  }
  return writeYaml(doc);
}

/** The manifest text with the folder of `file` (as `flows/`) in `include`, or null when an
 * entry covers the file already. */
export function ensureIncluded(manifest: string, file: string): string | null {
  if (includeCovers(includeEntries(manifest), file)) return null;
  const name = clean(file);
  return addInclude(manifest, name.includes("/") ? `${name.slice(0, name.lastIndexOf("/"))}/` : name);
}
