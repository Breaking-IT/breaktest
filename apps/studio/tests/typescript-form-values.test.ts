// What a form field shows of a TypeScript value and what it writes back: a field is the text of
// a template literal, `${vu.vars.name}` is a variable and `$${` is a `${` of the text itself.
import { test } from "node:test";
import assert from "node:assert/strict";
import { parse, parseDocument } from "yaml";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
import { applyForm, formModel, type FormProject } from "../src/lib/typescript-forms.ts";

const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const pick = (text: string, label: string) => all(typescriptOutline(text).outline).find((n) => n.label === label);
const fields = (text: string, label: string, project: FormProject = {}) => { const model = formModel(text, pick(text, label), project)!; const item = parse(model.yaml).flows.flow.steps[0]; return model.kind === "think" ? item : item[model.kind]; };
function edit(text: string, label: string, change: (fields: any) => void, project: FormProject = {}): string {
  const node = pick(text, label), model = formModel(text, node, project)!, plan = parse(model.yaml), item = plan.flows.flow.steps[0];
  change(model.kind === "think" ? item : item[model.kind]);
  const doc = parseDocument(model.yaml); doc.setIn(["flows", "flow", "steps", 0], item);
  return applyForm(text, text, node, doc.toString(), project);
}
const flowOf = (call: string) => `import { flow } from "breaktest";
const common = { "user-agent": "bt" };
export default flow({ name: "F" }, async (vu) => {
    ${call}
});`;
const request = flowOf(`await vu.get("/a", { name: "A", headers: { "x-h": "v" } });`);
/** The header `x-h` written as the field `value`, and the expression it became. */
function header(value: string): { written: string; shown: string } {
  const next = edit(request, "A", (r) => { r.headers["x-h"] = value; });
  const written = /"x-h": (.*) \} \}\);/.exec(next)![1];
  return { written, shown: fields(next, "A").headers["x-h"] };
}

test("form values round-trip as template text", () => {
  const cases: [string, string][] = [
    ["plain text", `"plain text"`],
    ["Bearer ${vu.vars.token}", "`Bearer ${vu.vars.token}`"],
    // Only a variable: the variable itself, not a template of one part.
    ["${vu.vars.token}", "vu.vars.token"],
    ['${vu.vars["user-id"]}', 'vu.vars["user-id"]'],
    // A `${` of the text, with and without code around it.
    ["cost $${price}", `"cost \${price}"`],
    ["$${a} and ${vu.vars.b}", "`\\${a} and ${vu.vars.b}`"],
    ["tick ` and back\\slash ${vu.vars.x}", "`tick \\` and back\\\\slash ${vu.vars.x}`"],
    ["tick ` and back\\slash", JSON.stringify("tick ` and back\\slash")],
    ["${vu.id}-${vu.iteration}", "`${vu.id}-${vu.iteration}`"],
  ];
  for (const [value, written] of cases) {
    const result = header(value);
    assert.equal(result.written, written, value);
    assert.equal(result.shown, value, `read back: ${value}`);
  }
});

test("source text is shown as the field writes it", () => {
  const read = (expression: string) => fields(flowOf(`await vu.get("/a", { name: "A", headers: { "x-h": ${expression} } });`), "A").headers["x-h"];
  assert.equal(read(`"a \${b}"`), "a $${b}");
  assert.equal(read("`a \\${b} ${vu.vars.c}`"), "a $${b} ${vu.vars.c}");
  assert.equal(read("vu.vars.token"), "${vu.vars.token}");
  assert.equal(read("`x\\`y`"), "x`y");
  // Text that ends in `$` before code would read back as `$${`: that header is code.
  const model = formModel(flowOf(`await vu.get("/a", { name: "A", headers: { "x-h": \`$\${vu.vars.p}\` } });`), pick(flowOf(`await vu.get("/a", { name: "A", headers: { "x-h": \`$\${vu.vars.p}\` } });`), "A"))!;
  assert.ok(model.notes.some((n) => n.includes("headers")), model.notes.join("\n"));
});

test("a field with an unclosed or empty ${ says how to write it", () => {
  assert.throws(() => header("a ${vu.vars.x"), /no closing `}`.*\$\$\{/);
  assert.throws(() => header("a ${}"), /not a TypeScript expression/);
});

test("headers: set is one shared header set; an own header spreads it", () => {
  const text = flowOf(`await vu.get("/a", { name: "A", headers: common });`);
  const read = fields(text, "A");
  assert.deepEqual(read.useHeaders, ["common"]);
  assert.equal(read.headers, undefined);
  // Unchanged, the source stays as it is.
  assert.equal(edit(text, "A", () => {}), text);
  const added = edit(text, "A", (r) => { r.headers = { "x-y": "z" }; });
  assert.match(added, /headers: \{ \.\.\.common, "x-y": "z" \}/);
  // A name that is not a header set stays code.
  const other = flowOf(`await vu.get("/a", { name: "A", headers: somethingElse });`);
  assert.equal(fields(other, "A").useHeaders, undefined);
  // A header set imported from another module of the project.
  const imported = `import { flow } from "breaktest";\nimport { browser } from "../shared/headers";\nexport default flow({ name: "F" }, async (vu) => {\n    await vu.get("/a", { name: "A", headers: browser });\n});`;
  assert.deepEqual(fields(imported, "A", { headerSets: ["browser"] }).useHeaders, ["browser"]);
  assert.equal(fields(imported, "A").useHeaders, undefined);
});

test("parallel: no concurrency is no limit; the option is written only when set", () => {
  const text = flowOf(`await vu.parallel([() => vu.get("/a"), () => vu.get("/b")]);`);
  assert.deepEqual(fields(text, "Parallel"), { steps: [] });
  const set = edit(text, "Parallel", (p) => { p.maxConcurrency = 100; });
  assert.match(set, /\], \{ concurrency: 100 \}\);/);
  // Removing it takes the options out again.
  assert.equal(edit(set, "Parallel", (p) => { delete p.maxConcurrency; }), text);
  const more = flowOf(`await vu.parallel([() => vu.get("/a")], { concurrency: 2, other: 1 });`);
  assert.match(edit(more, "Parallel", (p) => { delete p.maxConcurrency; }), /\], \{ other: 1 \}\);/);
  assert.throws(() => edit(text, "Parallel", (p) => { p.maxConcurrency = 0; }), /at least 1/);
});
