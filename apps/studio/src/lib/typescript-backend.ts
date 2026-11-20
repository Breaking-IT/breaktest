import type { Backend, Checked, OutlineNode, Transport } from "./backend.ts";
import { projectLabel } from "./recent-plans.ts";
import {
  isTypeScript,
  parseSource,
  projectVariables,
  resolveSleeps,
  typeScriptProjectName,
  typescriptOutline,
  type TypeScriptNode,
} from "./typescript-plan.ts";
import ts from "typescript";

function resolve(from: string, relative: string): string {
  const parts = `${from.slice(0, from.lastIndexOf("/") + 1)}${relative}`.split(
    "/",
  );
  const out: string[] = [];
  for (const part of parts) {
    if (part === "..") out.pop();
    else if (part !== ".") out.push(part);
  }
  return out.join("/");
}
/** A warning for each request whose literal `id` (or old `rec`) an earlier request call site already has; it
 *  names both places. A call in a loop or a shared function is one site, so the unexpanded outline is read. */
export function duplicateIds(
  outline: OutlineNode[],
  entry: string,
  root: string,
): Checked["diagnostics"] {
  const first = new Map<string, string>(),
    out: Checked["diagnostics"] = [];
  const place = (n: OutlineNode) =>
    n.file ? (n.file.startsWith("/") ? n.file : `${root}/${n.file}`) : entry;
  const visit = (nodes: OutlineNode[]) => {
    for (const n of nodes) {
      const id = (n as TypeScriptNode).rec;
      if (n.kind === "request" && id) {
        const at = `${n.file || entry.split("/").at(-1)}:${n.line}`,
          earlier = first.get(id);
        if (earlier)
          out.push({
            severity: "warning",
            code: "duplicate-id",
            message: `Request id \`${id}\` is also used at ${earlier}; an id names one request.`,
            file: place(n),
            line: n.line,
            column: 1,
            path: "",
          });
        else first.set(id, at);
      }
      visit(n.children);
    }
  };
  visit(outline);
  return out;
}
/** What Studio says about a plan in the YAML format, which it no longer opens. */
export const YAML_UNSUPPORTED =
  "YAML plans are no longer supported; open a TypeScript project (breaktest.config.ts)";
const isYaml = (path: string) => /\.ya?ml$/i.test(path);
/** The file a path opens: a `.ts` (or `.js`) file as it is, a folder by its `breaktest.config.ts`.
 *  A YAML plan, or a folder that only has a `breaktest.yaml`, is refused with `YAML_UNSUPPORTED`. */
export async function projectFile(
  api: Pick<Transport, "readFile" | "listFiles">,
  path: string,
): Promise<string> {
  if (isYaml(path)) throw new Error(YAML_UNSUPPORTED);
  if (isTypeScript(path)) return path;
  const folder = path.replace(/[\\/]+$/, "");
  const config = `${folder}/breaktest.config.ts`;
  try {
    await api.readFile(config);
    return config;
  } catch {
    /* not there: say why below */
  }
  let names: string[] = [];
  try {
    names = (await api.listFiles(folder))
      .filter((entry) => !entry.dir)
      .map((entry) => entry.name);
  } catch {
    /* no folder */
  }
  if (
    names.some(isYaml) &&
    names.some((name) => /^breaktest\.ya?ml$/i.test(name))
  )
    throw new Error(YAML_UNSUPPORTED);
  throw new Error(
    `${path} is not a TypeScript project: open a folder with a breaktest.config.ts, or a .ts file`,
  );
}
/** Opens and checks TypeScript projects on top of a transport. The outline is static; it never
 *  executes a config merely to render Studio. */
export function withTypeScript(api: Transport): Backend {
  let generation = 0;
  let modules = new Map<string, ReturnType<typeof analyze>>();
  const disk = new Map<string, { stamp: string; text: string }>();
  let lastProject = "",
    lastFiles: string[] = [];
  function analyze(file: string, text: string) {
    const checked = typescriptOutline(text, file),
      root = parseSource(text, file);
    const dependencies = root.statements
      .filter(ts.isImportDeclaration)
      .flatMap((node) => {
        if (
          !ts.isStringLiteral(node.moduleSpecifier) ||
          !node.moduleSpecifier.text.startsWith(".")
        )
          return [];
        const spec = node.moduleSpecifier.text,
          base = resolve(file, spec);
        const bindings = node.importClause?.namedBindings;
        return [
          {
            spec,
            candidates: /\.[cm]?[jt]s$/.test(base)
              ? [base]
              : [base + ".ts", base + ".js", base + "/index.ts"],
            line:
              root.getLineAndCharacterOfPosition(node.getStart(root)).line + 1,
            names:
              bindings && ts.isNamedImports(bindings)
                ? bindings.elements.map((e) => [
                    e.name.text,
                    e.propertyName?.text ?? e.name.text,
                  ])
                : [],
          },
        ];
      });
    return {
      text,
      checked,
      projectName: typeScriptProjectName(text, file),
      dependencies,
      variables: projectVariables(text, file),
    };
  }
  function moduleFor(cache: typeof modules, file: string, text: string) {
    const old = cache.get(file);
    if (old?.text === text) return old;
    const found = analyze(file, text);
    cache.set(file, found);
    return found;
  }
  function assemble(
    cache: typeof modules,
    path: string,
    files: string[],
    diagnostics: Checked["diagnostics"],
  ): Checked {
    const rootDir = path.slice(0, path.lastIndexOf("/"));
    const relative = (file: string) =>
      file === path ? "" : file.slice(rootDir.length + 1);
    const outline: OutlineNode[] = [],
      tests: Checked["tests"] = [],
      variables: Record<string, string> = {};
    const imports = new Map<
      string,
      Map<string, { file: string; exportName: string }>
    >();
    const known = new Set(files);
    for (const file of files) {
      const m = cache.get(file)!;
      const rel = relative(file);
      const stamp = (n: OutlineNode): OutlineNode => ({
        ...n,
        file: rel,
        detail:
          n.kind === "flow"
            ? `${rel || file.split("/").at(-1)}#${n.detail}`
            : n.detail,
        children: n.children.map(stamp),
      });
      outline.push(...m.checked.outline.map(stamp));
      tests.push(...m.checked.tests);
      diagnostics.push(...m.checked.diagnostics);
      Object.assign(variables, m.variables);
      const names = new Map<string, { file: string; exportName: string }>();
      for (const dep of m.dependencies) {
        const candidate = dep.candidates.find((c) => known.has(c));
        if (candidate)
          for (const [local, exportName] of dep.names)
            names.set(local, { file: relative(candidate), exportName });
      }
      imports.set(rel, names);
    }
    resolveSleeps(outline, variables, id => projectVariables(cache.get(path)?.text ?? "", path, id));
    diagnostics.push(...duplicateIds(outline, path, rootDir));
    const fragments = outline.filter((n) => n.kind === "fragment");
    const expand = (
      nodes: OutlineNode[],
      ancestors: Set<string>,
    ): OutlineNode[] =>
      nodes.map((node) => {
        const identity = `${node.file}:${node.detail}`;
        if (node.kind === "call" && !ancestors.has(identity)) {
          const imported = imports.get(node.file ?? "")?.get(node.detail);
          const target = fragments.find(
            (n) =>
              (n.file ?? "") === (imported?.file ?? node.file ?? "") &&
              n.label === (imported?.exportName ?? node.detail),
          );
          if (target) {
            const qualify = (nodes: OutlineNode[]): OutlineNode[] =>
              nodes.map((n) => ({
                ...n,
                path: [...n.path, "@caller", node.file ?? "", ...node.path],
                children: qualify(n.children),
              }));
            return {
              ...node,
              children: qualify(
                expand(target.children, new Set([...ancestors, identity])),
              ),
            };
          }
        }
        return { ...node, children: expand(node.children, ancestors) };
      });
    return {
      name: projectLabel(path, cache.get(path)?.projectName),
      diagnostics,
      outline: expand(outline, new Set()),
      tests,
      root: rootDir,
    };
  }
  async function check(
    path: string,
    buffers: Record<string, string>,
  ): Promise<Checked> {
    if (!isTypeScript(path))
      throw new Error(
        isYaml(path) ? YAML_UNSUPPORTED : `${path} is not a TypeScript file`,
      );
    const round = ++generation,
      snapshot = new Map(modules);
    const stamps = new Map<string, string>(),
      root = path.slice(0, path.lastIndexOf("/"));
    const index = (entries: Awaited<ReturnType<Transport["listFiles"]>>) => {
      for (const e of entries) {
        if (e.dir) index(e.children);
        else if (e.modified != null)
          stamps.set(root + "/" + e.path, e.size + ":" + e.modified);
      }
    };
    if (api.listFiles) index(await api.listFiles(root).catch(() => []));
    const files: string[] = [],
      seen = new Set<string>(),
      diagnostics: Checked["diagnostics"] = [];
    async function visit(file: string): Promise<boolean> {
      if (seen.has(file)) return true;
      const stamp = stamps.get(file),
        cached = disk.get(file);
      let text = buffers[file];
      if (text === undefined) {
        if (stamp && cached?.stamp === stamp) text = cached.text;
        else {
          try {
            text = await api.readFile(file);
          } catch {
            return false;
          }
          if (stamp && round === generation) disk.set(file, { text, stamp });
        }
      }
      seen.add(file);
      files.push(file);
      for (const dep of moduleFor(snapshot, file, text).dependencies) {
        let found = false;
        for (const candidate of dep.candidates)
          if (await visit(candidate)) {
            found = true;
            break;
          }
        if (!found)
          diagnostics.push({
            severity: "error",
            code: "ts-import",
            message: `Cannot resolve ${dep.spec}`,
            file,
            line: dep.line,
            column: 1,
            path: "",
          });
      }
      return true;
    }
    if (!(await visit(path))) throw new Error("Cannot read " + path);
    if (round === generation) {
      lastProject = path;
      lastFiles = files;
      for (const f of snapshot.keys()) if (!seen.has(f)) snapshot.delete(f);
      for (const f of disk.keys()) if (!seen.has(f)) disk.delete(f);
      modules = snapshot;
    }
    const result = assemble(snapshot, path, files, diagnostics);
    if (api.configurationCheck) {
      result.diagnostics = await api.configurationCheck(
        path,
        Object.fromEntries(files.map((f) => [f, snapshot.get(f)!.text])),
      );
    }
    return result;
  }
  function preview(path: string, file: string, text: string) {
    if (lastProject !== path || !lastFiles.includes(file)) return null;
    generation++;
    moduleFor(modules, file, text);
    return assemble(modules, path, lastFiles, []).outline;
  }
  async function open(target: string) {
    const path = await projectFile(api, target);
    const text = await api.readFile(path);
    return { path, text, checked: await check(path, { [path]: text }) };
  }
  return { ...api, check, open, preview };
}
