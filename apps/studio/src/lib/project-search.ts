import ts from "typescript";
import {
  HTTP_METHODS,
  headerSet,
  parseSource,
  typescriptOutline,
  type TypeScriptNode,
} from "./typescript-plan.ts";

export type Scope = "all" | "urls" | "headers" | "bodies" | "names" | "parameters";
export type Query = {
  term: string;
  regex: boolean;
  exact: boolean;
  word: boolean;
  scope: Scope | Scope[];
};
export type Match = {
  file: string;
  from: number;
  to: number;
  line: number;
  label: string;
  value: string;
  groups: (string | undefined)[];
  named?: Record<string, string>;
};
type Span = { start: number; end: number; label: string; scope: Scope };

function classify(literal: ts.Node, root: ts.SourceFile): Scope {
  let child = literal;
  const keys: string[] = [];
  for (
    let parent = child.parent;
    parent;
    child = parent, parent = parent.parent
  ) {
    if (ts.isTemplateSpan(parent) && parent.expression === child) return "all";
    if (ts.isPropertyAssignment(parent)) {
      if (parent.name === child) return "all";
      if (ts.isComputedPropertyName(parent.name)) return "all";
      keys.push((parent.name as ts.Identifier | ts.StringLiteral).text);
      continue;
    }
    if (ts.isCallExpression(parent)) {
      const index = parent.arguments.indexOf(child as ts.Expression);
      if (ts.isIdentifier(parent.expression)) {
        if (
          parent.expression.text === "flow" &&
          index === 0 &&
          keys.length === 1 &&
          keys[0] === "name"
        )
          return "names";
        if (parent.expression.text === "defineProject" && index === 0) {
          if (keys.length === 1 && keys[0] === "name") return "names";
          if (
            keys.at(-1) === "profiles" &&
            keys[0] === "baseUrl" &&
            keys[1] === "http"
          )
            return "urls";
          if (keys.at(-1) === "profiles" && keys[1] === "headers")
            return "headers";
        }
        return "all";
      }
      if (
        !ts.isPropertyAccessExpression(parent.expression) ||
        parent.expression.expression.getText(root) !== "vu"
      )
        return "all";
      const method = parent.expression.name.text;
      if (method === "transaction" && index === 0 && !keys.length)
        return "names";
      if (!HTTP_METHODS.includes(method) && method !== "request") return "all";
      const url = method === "request" ? 1 : 0;
      if (index === url && !keys.length) return "urls";
      if (index !== url + 1) return "all";
      const option = keys.at(-1);
      if (option === "headers") return "headers";
      if (option === "query") return "parameters";
      if (option === "name") return "names";
      return option && bodyOptions.has(option)
        ? "bodies"
        : "all";
    }
    if (
      ts.isVariableDeclaration(parent) &&
      ts.isVariableDeclarationList(parent.parent) &&
      ts.isVariableStatement(parent.parent.parent) &&
      headerSet(parent.parent.parent)
    )
      return "headers";
    if (
      !(
        ts.isTemplateExpression(parent) ||
        ts.isTemplateSpan(parent) ||
        ts.isAsExpression(parent) ||
        ts.isParenthesizedExpression(parent) ||
        ts.isArrayLiteralExpression(parent) ||
        ts.isObjectLiteralExpression(parent)
      )
    )
      return "all";
  }
  return "all";
}

const bodyOptions = new Set(["body", "json", "form", "multipart"]);

function requestBodyExpression(node: ts.Node): ts.Expression | undefined {
  if (!ts.isPropertyAssignment(node) && !ts.isShorthandPropertyAssignment(node)) return;
  if (!ts.isIdentifier(node.name) && !ts.isStringLiteral(node.name)) return;
  if (!bodyOptions.has(node.name.text)) return;
  const options = node.parent, call = options.parent;
  if (!ts.isObjectLiteralExpression(options) || !ts.isCallExpression(call) || !ts.isPropertyAccessExpression(call.expression)) return;
  const { expression: receiver, name } = call.expression;
  if (!ts.isIdentifier(receiver) || receiver.text !== "vu") return;
  if (name.text !== "request" && !HTTP_METHODS.includes(name.text)) return;
  if (options !== call.arguments[name.text === "request" ? 2 : 1]) return;
  return ts.isPropertyAssignment(node) ? node.initializer : node.name;
}

export function indexSource(text: string, file: string, purpose: "search" | "flag" = "search") {
  const lines = [0];
  for (let i = text.indexOf("\n"); i !== -1; i = text.indexOf("\n", i + 1))
    lines.push(i + 1);
  const spans: Span[] = [],
    labels: Span[] = [];
  if (!file || /\.ts$/.test(file)) {
    const root = parseSource(text, file || "breaktest.config.ts");
    function visit(node: ts.Node) {
      // Flag the request when any part of its body expression matches. Replacements
      // keep their narrower literal spans so they do not rename keys or identifiers.
      const body = purpose === "flag" && requestBodyExpression(node);
      if (body) {
        spans.push({start: body.getStart(root), end: body.end, label: "", scope: "bodies"});
        return;
      }
      if (
        ts.isStringLiteralLike(node) ||
        node.kind === ts.SyntaxKind.TemplateHead ||
        node.kind === ts.SyntaxKind.TemplateMiddle ||
        node.kind === ts.SyntaxKind.TemplateTail
      ) {
        const scope = classify(node, root);
        if (scope !== "all")
          spans.push({
            start: node.getStart(root) + 1,
            end:
              node.end -
              (node.kind === ts.SyntaxKind.TemplateHead ||
              node.kind === ts.SyntaxKind.TemplateMiddle
                ? 2
                : 1),
            scope,
            label: "",
          });
      }
      ts.forEachChild(node, visit);
    }
    visit(root);
    function outline(nodes: TypeScriptNode[], parent: string) {
      for (const n of nodes) {
        const label = parent ? parent + " / " + n.label : n.label;
        labels.push({ ...n.source, label, scope: "all" });
        outline(n.children as TypeScriptNode[], label);
      }
    }
    outline(typescriptOutline(text, file).outline as TypeScriptNode[], "");
  }
  return { text, file, lines, spans, labels };
}
export function search(
  index: ReturnType<typeof indexSource>,
  q: Query,
): Match[] {
  if (!q.term) return [];
  const pattern = q.regex
    ? q.term
    : q.term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const re = new RegExp(
    q.word
      ? "(?<![\\p{L}\\p{N}_])(?:" + pattern + ")(?![\\p{L}\\p{N}_])"
      : pattern,
    "gu" + (q.exact ? "" : "i"),
  );
  const selected = new Set(Array.isArray(q.scope) ? q.scope : [q.scope]);
  const out: Match[] = [],
    active: Span[] = [];
  let line = 0,
    span = 0,
    label = 0;
  for (const m of index.text.matchAll(re)) {
    const from = m.index!,
      to = from + m[0].length;
    while (index.spans[span] && index.spans[span].end < from) span++;
    const scope = index.spans[span];
    if (
      !selected.has("all") &&
      !(scope && selected.has(scope.scope) && from >= scope.start && to <= scope.end)
    )
      continue;
    while (index.labels[label] && index.labels[label].start <= from)
      active.push(index.labels[label++]);
    while (active.length && active.at(-1)!.end <= from) active.pop();
    while (index.lines[line + 1] <= from) line++;
    out.push({
      file: index.file,
      from,
      to,
      line: line + 1,
      label: active.at(-1)?.label ?? "",
      value: m[0],
      groups: m.slice(1),
      named: m.groups,
    });
  }
  return out;
}
export function replaceMatches(
  source: string,
  matches: Match[],
  replacement: string,
  regex: boolean,
) {
  let out = "",
    at = 0;
  for (const m of matches) {
    if (m.from < at || source.slice(m.from, m.to) !== m.value)
      throw new Error("Search results are stale.");
    const value = regex
      ? replacement.replace(/\$(\$|&|\d{1,2}|<[^>]+>)/g, (full, key: string) =>
          key === "$"
            ? "$"
            : key === "&"
              ? m.value
              : key.startsWith("<")
                ? (m.named?.[key.slice(1, -1)] ?? "")
                : Number(key) > 0 && Number(key) <= m.groups.length
                  ? (m.groups[Number(key) - 1] ?? "")
                  : full,
        )
      : replacement;
    out += source.slice(at, m.from) + value;
    at = m.to;
  }
  return out + source.slice(at);
}
