import { test } from "node:test";
import assert from "node:assert/strict";
import { EditorState } from "@codemirror/state";
import { javascript } from "@codemirror/lang-javascript";
import { createTsService, virtualName, applyEdits, type TsService } from "../src/lib/ts-service.ts";
import { createHandler } from "../src/lib/ts-handler.ts";
import { TsClient, type Transport } from "../src/lib/ts-client.ts";
import { boostOf, iconOf, inObjectLiteral, shouldComplete } from "../src/lib/ts-editor.ts";
import { newTypeScriptProject, starterFlow } from "../src/lib/new-project.ts";
import { diskDeclarations } from "./support/declarations.ts";
import { generatedFlow } from "./support/generated-flow.ts";

const declarations = diskDeclarations();
const CONFIG = virtualName("breaktest.config.ts");
const FLOW = virtualName("flow.ts");

/** A service with one file; `|` in the text marks the cursor, and is not part of the file. */
function open(marked: string, file = FLOW, extra: Record<string, string> = {}): { service: TsService; at: number; text: string } {
  const at = marked.indexOf("|");
  const text = marked.replace("|", "");
  const service = createTsService(declarations);
  for (const [name, content] of Object.entries(extra)) service.setFile(name, content);
  service.setFile(file, text);
  return { service, at, text };
}
const names = (service: TsService, file: string, at: number) => (service.complete(file, at, true)?.entries ?? []).map((e) => e.name);
const body = (code: string) => `import { flow } from "breaktest";\nexport const f = flow({ name: "F" }, async (vu) => {\n${code}\n});\n`;

test("typing a prefix inside vu.sleep({ }) offers random", () => {
  const { service, at } = open(body("  await vu.sleep({ ra| });"));
  const found = service.complete(FLOW, at, false)!;
  assert.ok(found.entries.some((e) => e.name === "random" && iconOf(e.kind) === "property"), "random is offered");
  // The word typed so far is what the editor replaces.
  assert.deepEqual(found.replacement, { start: at - 2, length: 2 });
});

test("an empty position inside vu.sleep({ }) offers the members of SleepDelay", () => {
  const { service, at } = open(body("  await vu.sleep({ | });"));
  assert.deepEqual(names(service, FLOW, at).sort(), ["fixed", "gaussian", "random"]);
});

test("the members of random are min and max", () => {
  const { service, at } = open(body(`  await vu.sleep({ random: { | } });`));
  assert.deepEqual(names(service, FLOW, at).sort(), ["max", "min"]);
});

test("request option names are offered inside vu.get(url, { })", () => {
  const { service, at } = open(body(`  await vu.get("/x", { | });`));
  const found = names(service, FLOW, at);
  for (const option of ["id", "headers", "query", "json", "extract", "check", "after", "name"]) assert.ok(found.includes(option), `${option} offered`);
  assert.ok(!found.includes("method"), "method is not an option of vu.get");
});

test("string literal unions complete: from: \"…\"", () => {
  const { service, at } = open(body(`  await vu.get("/x", { extract: { t: { from: "|" } } });`));
  const found = service.complete(FLOW, at, true)!;
  assert.ok(found.entries.length > 0 && found.entries.every((e) => e.kind === "string"));
  assert.ok(found.entries.some((e) => e.name === "headers"));
  assert.equal(found.replacement?.start, at, "replaces from after the quote");
});

test("vu. offers the members of the virtual user", () => {
  const { service, at } = open(body("  vu.|"));
  const found = names(service, FLOW, at);
  for (const member of ["get", "post", "transaction", "parallel", "sleep", "vars"]) assert.ok(found.includes(member), `${member} offered`);
  assert.ok(!found.includes("setTimeout") && !found.includes("Array"), "only members after a dot");
});

test("flows can use and complete the global logger without an import", () => {
  const { service, at } = open(body('logs.|info("ready"); logs.warn("retry", 2); logs.error(new Error("failed")); log.info("legacy");'));
  assert.deepEqual(service.diagnostics(FLOW), []);
  assert.deepEqual(names(service, FLOW, at).sort(), ["debug", "error", "info", "warn"]);
});

test("completion details carry the signature and the doc comment", () => {
  const { service, at } = open(body("  vu.|"));
  const vars = service.complete(FLOW, at, true)!.entries.find((e) => e.name === "vars")!;
  const details = service.details(FLOW, at, "vars", vars.source, vars.data)!;
  assert.match(details.display, /vars: Vars/);
  assert.match(details.documentation, /extract/i);
});

test("hover on vu.transaction shows its signature", () => {
  const { service, text } = open(body(`  await vu.transaction("t", async () => {});`));
  const hover = service.hover(FLOW, text.indexOf("transaction") + 3)!;
  assert.equal(text.slice(hover.start, hover.start + hover.length), "transaction");
  assert.match(hover.display, /transaction<\w+>\(name: string, body: \(\) => Promise<\w+>, options\?: TransactionOptions\): Promise<\w+>/);
});

test("hover shows the doc comment of the declaration", () => {
  const { service, text } = open(body(`  vu.log.info(String(vu.vars.token));`));
  const hover = service.hover(FLOW, text.indexOf("vars") + 1)!;
  assert.match(hover.display, /vars: Vars/);
  assert.match(hover.documentation, /extract/i);
});

test("hover on something without a type is null", () => {
  const { service } = open(body("  // a comment"));
  assert.equal(service.hover(FLOW, 3), null);
});

test("a wrong option is a diagnostic at that property", () => {
  const { service, text } = open(body(`  await vu.get("/x", { nope: 1 });`));
  const found = service.diagnostics(FLOW);
  assert.equal(found.length, 1);
  assert.equal(found[0].severity, "error");
  assert.equal(found[0].syntax, false);
  assert.equal(text.slice(found[0].from, found[0].to), "nope");
  assert.match(found[0].message, /'nope' does not exist in type/);
});

test("a wrong value type is a diagnostic on the value", () => {
  const { service, text } = open(body(`  await vu.sleep({ fixed: 5 });`));
  const [d] = service.diagnostics(FLOW);
  assert.equal(text.slice(d.from, d.to), "fixed");
  assert.match(d.message, /Type 'number' is not assignable/);
});

test("a syntax error is reported as syntax, without type errors of the same file", () => {
  const { service } = open(body(`  await vu.get("/x", { id: });\n  const n: number = "s";`));
  const found = service.diagnostics(FLOW);
  assert.ok(found.length > 0 && found.every((d) => d.syntax));
});

test("open workload stages accept /m and /sec rate aliases", () => {
  const { service } = open(`import type { Stage } from "breaktest";
export const stage: Stage = { rate: "4500/m", rampTo: "75/sec" };`, CONFIG);
  assert.deepEqual(service.diagnostics(CONFIG), []);
});

test("the starter project has no diagnostics, without breaktest types on disk", () => {
  const { service } = open(newTypeScriptProject("Shop"), CONFIG, { [virtualName("flows/main.ts")]: starterFlow });
  assert.deepEqual(service.diagnostics(CONFIG), []);
});

test("a flow imported from another project file resolves and completes in flows: [{ flow: }]", () => {
  const flows = `import { flow } from "breaktest";\nexport const checkout = flow({ name: "Checkout" }, async (vu) => { await vu.get("/pay"); });\n`;
  const config = `import { defineProject } from "breaktest";\nimport { checkout } from "./flows/checkout";\nexport default defineProject({ tests: { load: { duration: "1m", flows: [{ flow: | }] } } });\n`;
  const { service, at, text } = open(config, CONFIG, { [virtualName("flows/checkout.ts")]: flows });
  assert.ok(names(service, CONFIG, at).includes("checkout"));
  service.setFile(CONFIG, text.replace("flow: ", "flow: checkout"));
  assert.deepEqual(service.diagnostics(CONFIG), [], "no 'cannot find module'");
  // A wrong flow value is told.
  service.setFile(CONFIG, text.replace("flow: ", "flow: 3"));
  assert.equal(service.diagnostics(CONFIG).length, 1);
});

test("an export of a project file that is not imported yet comes with its import", () => {
  const flows = `import { flow } from "breaktest";\nexport const checkout = flow({ name: "Checkout" }, async (vu) => { await vu.get("/pay"); });\n`;
  const config = `import { defineProject } from "breaktest";\nexport default defineProject({ tests: { load: { duration: "1m", flows: [{ flow: chec| }] } } });\n`;
  const { service, at } = open(config, CONFIG, { [virtualName("flows/checkout.ts")]: flows });
  const entry = service.complete(CONFIG, at, false)!.entries.find((e) => e.name === "checkout");
  assert.ok(entry?.hasAction && entry.source);
  const details = service.details(CONFIG, at, "checkout", entry.source, entry.data)!;
  const fixed = applyEdits(service.text(CONFIG)!, details.edits);
  assert.match(fixed, /import \{ checkout \} from "\.\/flows\/checkout";/);
});

test("a missing relative import is an error, and 'breaktest' is not", () => {
  const { service } = open(`import { flow } from "breaktest";\nimport { nope } from "./missing";\nexport const f = flow({ name: "F" }, async (vu) => { nope; });\n`);
  const found = service.diagnostics(FLOW);
  assert.equal(found.length, 1);
  assert.match(found[0].message, /Cannot find module '\.\/missing'/);
});

test("ordinary code sees the ES2022 standard library but no DOM", () => {
  const { service } = open(body(`  const a = [1, 2].at(-1);\n  const o = Object.fromEntries([["a", 1]]);\n  await new Promise<void>((r) => r());\n  vu.log.info(String(a), JSON.stringify(o));`));
  assert.deepEqual(service.diagnostics(FLOW), []);
  const dom = open(body(`  document.title;`));
  assert.match(dom.service.diagnostics(FLOW)[0].message, /Cannot find name 'document'/);
});

test("an edit changes only what it says, and equals setting the new text", () => {
  const { service, at } = open(body("  await vu.sleep({ | });"));
  assert.ok(service.edit(FLOW, [{ from: at, to: at, insert: "ra" }]));
  const found = service.complete(FLOW, at + 2, false)!;
  assert.ok(found.entries.some((e) => e.name === "random"));
  assert.equal(applyEdits("abcdef", [{ from: 1, to: 2, insert: "XX" }, { from: 4, to: 4, insert: "-" }]), "aXXcd-ef");
  assert.equal(service.edit(virtualName("unknown.ts"), []), false);
});

test("a file removed from the project no longer resolves", () => {
  const { service } = open(`import { x } from "./other";\nexport const y = x;\n`, FLOW, { [virtualName("other.ts")]: "export const x = 1;\n" });
  assert.deepEqual(service.diagnostics(FLOW), []);
  service.retain([FLOW]);
  assert.match(service.diagnostics(FLOW)[0].message, /Cannot find module/);
});

test("JavaScript files complete too, without type errors", () => {
  const js = virtualName("flow.js");
  const { service, at } = open(`import { flow } from "breaktest";\nexport const f = flow({ name: "F" }, async (vu) => { vu.| });\n`, js);
  assert.ok(names(service, js, at).includes("get"));
  service.setFile(js, `import { flow } from "breaktest";\nexport const f = flow({ name: "F" }, async (vu) => { await vu.get("/x", { nope: 1 }); });\n`);
  assert.deepEqual(service.diagnostics(js), [], "JavaScript is not type-checked");
});

test("signature help names the active parameter", () => {
  const { service, at } = open(body(`  await vu.get("/x", |);`));
  const help = service.signature(FLOW, at)!;
  assert.match(help.items[help.active].prefix, /^get\(/);
  assert.equal(help.activeParameter, 1);
  assert.ok(help.items[help.active].examples?.some(example => example.includes('vu.get("/products/42"')));
  assert.equal(help.items[help.active].parameters[0].label, "url: string");
});

test("the language service and the worker protocol agree: messages in, answers out, in order", async () => {
  const handle = createHandler(createTsService(declarations));
  const transport: Transport = { onmessage: () => {}, onerror: () => {}, terminate() {}, post: (message) => queueMicrotask(() => transport.onmessage(handle(message))) };
  const client = new TsClient(() => transport);
  const text = body("  await vu.sleep({ ra });");
  await client.files({ [FLOW]: text });
  const at = text.indexOf("ra }") + 2;
  const found = await client.complete(FLOW, at, false);
  assert.ok(found?.entries.some((e) => e.name === "random"));
  // Changes are posted and the next question already sees them (no await between).
  void client.edit(FLOW, [{ from: at, to: at, insert: "ndom" }]);
  const hover = await client.hover(FLOW, text.indexOf("sleep") + 1);
  assert.match(hover!.display, /sleep\(duration: SleepDelay\)/);
  const problems = await client.diagnostics(FLOW);
  assert.equal(problems.length, 1, "{ random } without a value is wrong");
  assert.equal(await client.edit(virtualName("none.ts"), []), false);
});

test("the client falls back to the main-thread service when the worker cannot start", async () => {
  const handle = createHandler(createTsService(declarations));
  const fallback: Transport = { onmessage: () => {}, onerror: () => {}, terminate() {}, post: (message) => queueMicrotask(() => fallback.onmessage(handle(message))) };
  const client = new TsClient(() => { throw new Error("no workers"); }, () => fallback);
  let reset = 0;
  client.onReset = () => { reset++; };
  await client.files({ [FLOW]: body("  vu.") });
  assert.ok((await client.complete(FLOW, body("  vu.").indexOf("vu.") + 3, true))?.entries.some((e) => e.name === "get"));
  assert.equal(reset, 1);
  const none = new TsClient(() => { throw new Error("no workers"); });
  await assert.rejects(none.hover(FLOW, 0), /unavailable/);
});

test("completion kinds, boosts and triggers", () => {
  assert.equal(iconOf("method"), "method");
  assert.equal(iconOf("enum member"), "constant");
  assert.equal(iconOf("string"), "text");
  assert.equal(iconOf("local var"), "variable");
  assert.ok(boostOf({ sortText: "11" }) > boostOf({ sortText: "15" }));
  assert.ok(boostOf({ sortText: "15" }) > boostOf({ sortText: "16" }));
  assert.ok(boostOf({ sortText: "11", kindModifiers: "deprecated" }) < boostOf({ sortText: "15" }));
  assert.deepEqual(shouldComplete("ra", " ", false), { ask: true, trigger: undefined });
  assert.deepEqual(shouldComplete("ra", ".", false), { ask: true, trigger: "." });
  assert.equal(shouldComplete("12", " ", false).ask, false, "no completion inside a number");
  assert.equal(shouldComplete("", " ", false).ask, false, "a space asks for nothing");
  assert.equal(shouldComplete("", " ", true).ask, true, "Ctrl-Space does");
  assert.deepEqual(shouldComplete("", '"', false), { ask: true, trigger: '"' });
});

test("a new line inside an object literal is a place for a property name; a block is not", () => {
  const state = (marked: string) => ({ state: EditorState.create({ doc: marked.replace("|", ""), extensions: [javascript({ typescript: true })] }), at: marked.indexOf("|") });
  for (const marked of [`vu.sleep({\n  |\n});`, `vu.get("/x", {\n  id: "a",\n  |\n});`, `const o = {|};`]) {
    const { state: s, at } = state(marked);
    assert.equal(inObjectLiteral(s, at), true, marked);
  }
  for (const marked of [`async (vu) => {\n  |\n};`, `if (a) {\n  |\n}`, `foo(|);`]) {
    const { state: s, at } = state(marked);
    assert.equal(inObjectLiteral(s, at), false, marked);
  }
});

test("a generated 7,000-line flow checks clean and completes after an edit", () => {
  const text = generatedFlow(7000);
  assert.ok(text.split("\n").length >= 6990);
  const service = createTsService(declarations);
  service.setFile(CONFIG, text);
  assert.deepEqual(service.diagnostics(CONFIG), []);
  const at = text.indexOf("vu.sleep({ ", 100000) + 11;
  service.edit(CONFIG, [{ from: at, to: at, insert: "ra" }]);
  assert.ok(service.complete(CONFIG, at + 2, false)!.entries.some((e) => e.name === "random"));
  service.edit(CONFIG, [{ from: at + 2, to: at + 2, insert: "x" }]);
  assert.ok(service.diagnostics(CONFIG).some((d) => d.message.includes("'raxrandom'")));
});

test("an all-match extractor makes its vu.vars name a string[]; other names stay text", () => {
  const code = body(`  const r = await vu.get("/list", { extract: { items: { jsonpath: "$.items[*].id", which: "all" }, token: { jsonpath: "$.t" } } });
  const all: string[] = r.extracted.items;
  const one = r.extracted.token;
  if (one !== undefined) { const t: string = one; }
  await vu.get("/x", { headers: { x: vu.vars.token } });
  const tenth: string = vu.vars.items[9];
  const count: number = vu.vars.items.length;
  for (const id of vu.vars.items) { const text: string = id; }
  await vu.get(\`/next/\${vu.vars.items[1]}\`);
  vu.vars.items.|length;`);
  const { service, at, text } = open(code);
  assert.deepEqual(service.diagnostics(FLOW).map((p) => p.message), [], "array use and text use check clean");
  // Completion after vu.vars.items. offers the members of an array.
  const offered = names(service, FLOW, at);
  for (const member of ["length", "map", "at"]) assert.ok(offered.includes(member), `${member} offered`);
  assert.ok(!offered.includes("split"), "no string members");
  // Misuse is a type error.
  service.setFile(FLOW, text.replace("\n  vu.vars.items.length;", `\n  await vu.get("/z", { headers: { x: vu.vars.items } }); vu.vars.items.split("\\n"); const bad: string = r.extracted.items;`));
  const errors = service.diagnostics(FLOW).map((p) => p.message);
  assert.equal(errors.length, 3, errors.join("\n"));
  assert.ok(errors.some((m) => /'string\[\]' is not assignable to type 'string'/.test(m)), errors.join("\n"));
  assert.ok(errors.some((m) => /Property 'split' does not exist on type 'string\[\]'/.test(m)), errors.join("\n"));
});

test("the declaration of all-match variables follows edits, other files and match: \"all\"", () => {
  const other = virtualName("other.ts");
  const { service } = open(body(`  await vu.get("/a", { extract: { items: { jsonpath: "$.a" } } });`), FLOW, {
    [other]: `export const x = { extract: { ids: { regex: "id=(\\\\d+)", match: "all" }, both: { css: "a", which: "all" } }, y: { extract: { both: { css: "b" } } } };\n`,
  });
  assert.equal(service.varsDeclaration(), `// Generated by bt from the project's variables.
// \`bt init-types\` writes it and \`bt check --typecheck\` refreshes it; do not edit.
declare module "breaktest" {
    interface KnownVars {
        /** extracted by GET /a, flow.ts line 3 */
        "items": string;
    }
    interface ListVars {
        /** extracted by a request, other.ts line 1 (list: all matches); extracted by a request, other.ts line 1 */
        "both": string | string[];
        /** extracted by a request, other.ts line 1 (list: all matches) */
        "ids": string[];
    }
}
`);
  // Text use of a name that is text in this project checks clean; an all-match name becomes one after an edit.
  service.setFile(FLOW, body(`  await vu.get("/a", { extract: { items: { jsonpath: "$.a", which: "all" } } });\n  const n: number = vu.vars.items.length;`));
  assert.deepEqual(service.diagnostics(FLOW).map((p) => p.message), []);
  assert.match(service.varsDeclaration(), /"items": string\[\];/);
  service.retain([FLOW]);
  assert.doesNotMatch(service.varsDeclaration(), /"ids"/);
  service.setFile(FLOW, body(`  await vu.get("/a", { extract: { items: { jsonpath: "$.a" } } });\n  await vu.get("/b", { headers: { x: vu.vars.items } });`));
  assert.deepEqual(service.diagnostics(FLOW).map((p) => p.message), [], "text again after the extractor stops keeping all matches");
});

// ---- Known variables after vu.vars. ------------------------------------------------------------

const projectFiles = () => ({
  [CONFIG]: `import { defineProject } from "breaktest";\nexport default defineProject({ profiles: { local: { variables: { thinkMin: "1s", recorded: "5s" } } }, tests: {} });\n`,
  [virtualName("flows/login.ts")]: `export async function login(vu: import("breaktest").VU) {\n  await vu.post("/api/login", { extract: { csrf: { regex: "t=(\\\\w+)" }, ids: { regex: "i=(\\\\d+)", which: "all" } } });\n  vu.vars.cursor = "0";\n}\n`,
});

test("vu.vars. offers the project's variables with where they come from", () => {
  const { service, at } = open(body(`  await vu.get("/api/csrf", { extract: { basketType: { regex: "b=(\\\\w+)", default: "NOT_FOUND" } } });\n  vu.vars.|`), FLOW, projectFiles());
  const found = service.complete(FLOW, at, false, ".")!;
  const offered = found.entries.map((e) => e.name);
  for (const name of ["basketType", "thinkMin", "recorded", "csrf", "ids", "cursor"]) assert.ok(offered.includes(name), `${name} offered`);
  // Known names are properties, listed ahead of nothing else: the index signature adds no entries.
  assert.equal(found.entries.find((e) => e.name === "basketType")!.kind, "property");
  assert.equal(offered.length, new Set(offered).size);
  const detail = (name: string) => service.details(FLOW, at, name)!;
  assert.match(detail("basketType").documentation, /extracted by GET \/api\/csrf, flow\.ts line 3/);
  assert.match(detail("thinkMin").documentation, /profile variable thinkMin = 1s/);
  assert.match(detail("csrf").documentation, /extracted by POST \/api\/login, flows\/login\.ts line 2/, "from another project file");
  assert.match(detail("cursor").documentation, /assigned in code, flows\/login\.ts line 3/);
  assert.match(detail("ids").documentation, /list: all matches/);
  assert.match(detail("ids").display, /string\[\]/);
  assert.match(detail("basketType").display, /: string$/);
});

test("vu. offers vars, and the names follow edits of the file", () => {
  const { service, at } = open(body(`  vu.|`), FLOW, projectFiles());
  assert.ok(names(service, FLOW, at).includes("vars"));
  const text = service.text(FLOW)!;
  service.setFile(FLOW, text.replace("  vu.\n", `  await vu.get("/x", { extract: { fresh: { jsonpath: "$.f" } } });\n  vu.vars.\n`));
  const next = service.text(FLOW)!.indexOf("vu.vars.") + "vu.vars.".length;
  assert.ok(names(service, FLOW, next).includes("fresh"));
});

test("${vu.vars. inside a template literal offers the names, and hover shows the source", () => {
  const { service, at, text } = open(body("  await vu.get(`https://example/${vu.vars.|}?x=1`);"), FLOW, projectFiles());
  const found = service.complete(FLOW, at, false, ".")!;
  assert.ok(found.entries.some((e) => e.name === "csrf"), "offered after the dot inside ${ }");
  assert.ok(found.entries.some((e) => e.name === "thinkMin"));
  assert.deepEqual(shouldComplete("", ".", false), { ask: true, trigger: "." }, "the editor asks after the dot");
  assert.deepEqual(shouldComplete("vu", "{", false), { ask: true, trigger: undefined }, "and while typing vu after ${");
  const typed = open(body("  await vu.get(`https://example/${vu.|}`);"), FLOW, projectFiles());
  assert.ok(names(typed.service, FLOW, typed.at).includes("vars"), "vu. inside ${ } offers vars");
  // Hover on a name inside the template shows where it comes from.
  const withName = text.replace("vu.vars.}", "vu.vars.csrf}");
  service.setFile(FLOW, withName);
  const hover = service.hover(FLOW, withName.indexOf("csrf}") + 1)!;
  assert.match(hover.display, /KnownVars\["csrf"\]: string/);
  assert.match(hover.documentation, /extracted by POST \/api\/login/);
});

test("a name the scanner cannot see still checks as text, and known names keep their types", () => {
  const { service } = open(body(`  const a: string = vu.vars.neverSeen;\n  const b: string = vu.vars["also" + "dynamic"];\n  const c: string = vu.vars.csrf;\n  const d: string[] = vu.vars.ids;\n  vu.vars.later = "x";\n  await vu.get("/p", { headers: { x: vu.vars.thinkMin } });`), FLOW, projectFiles());
  assert.deepEqual(service.diagnostics(FLOW).map((p) => p.message), []);
  service.setFile(FLOW, body(`  const bad: number = vu.vars.csrf;`));
  assert.equal(service.diagnostics(FLOW).length, 1);
});

test("known variables are found in extract options of vu.request, profile files and csv() sources", () => {
  const { service } = open(body(`  await vu.request("put", "/api/basket", { extract: { basket: { jsonpath: "$.b" } } });\n  vu.vars["viaIndex"] = "1";\n  const users = csv("data/users.csv", { variables: ["login", "secret"] });`), FLOW, {
    [CONFIG]: `export default { profiles: { p: { files: [{ file: "data/items.csv", variables: ["sku"] }] } } };\n`,
  });
  const declaration = service.varsDeclaration();
  assert.match(declaration, /extracted by PUT \/api\/basket, flow\.ts line 3 \*\/\n\s+"basket": string;/);
  assert.match(declaration, /assigned in code, flow\.ts line 4 \*\/\n\s+"viaIndex": string;/);
  assert.match(declaration, /CSV column of data\/users\.csv \*\/\n\s+"login": string;/);
  assert.match(declaration, /CSV column of data\/items\.csv \*\/\n\s+"sku": string;/);
});

test("the declaration of the shared fixture project is the text bt init-types writes", async () => {
  const { readdirSync, readFileSync, statSync } = await import("node:fs");
  const { join } = await import("node:path");
  const root = new URL("./fixtures/vars-project/", import.meta.url).pathname;
  const service = createTsService(declarations);
  const walk = (dir: string, prefix: string) => {
    for (const name of readdirSync(dir).sort()) {
      const full = join(dir, name);
      if (statSync(full).isDirectory()) walk(full, `${prefix}${name}/`);
      else if (/\.ts$/.test(name) && !/\.d\.ts$/.test(name)) service.setFile(virtualName(`${prefix}${name}`), readFileSync(full, "utf8"));
    }
  };
  walk(root, "");
  assert.equal(service.varsDeclaration(), readFileSync(join(root, "expected-vars.d.ts"), "utf8"));
});

test("navigation follows local, imported and module definitions and shows host declarations", () => {
  const helper = virtualName("lib/helper.ts"), module = "export function send() {}";
  const { service, text } = open('import {send} from "./lib/helper"; const local = send; local();', FLOW, {[helper]:module});
  for (const [pos, file, start] of [[text.lastIndexOf("local"), FLOW, text.indexOf("local")], [text.lastIndexOf("send"), helper, module.indexOf("send")], [text.indexOf("./lib") + 2, helper, 0]] as const) {
    const t = service.definition(FLOW, pos).targets[0];
    assert.deepEqual([t?.file,t?.pos], [file,start]);
  }
  const project = open(body('await vu.get("/");'));
  const result = project.service.definition(FLOW,project.text.indexOf("vu.get")+3);
  assert.deepEqual(result.targets, []);
  assert.match(result.hover!.documentation,/HTTP GET/);
});

test("variable origins include each profile, override, CSV, extractor and assignment", () => {
  const config = '({profiles:{ local:{variables:{ x:"demo" }, files:["data/users.csv"]}, acc:{variables:{x:"other"}} }})';
  const text = 'import { flow } from "breaktest"; flow({name:"F",overrides:{variables:{ x: "flow" }}},async vu=>{await vu.get("/a",{extract:{x:{jsonpath:"$.id"}}}); vu.vars.x = "now"; console.log(vu.vars["x"],vu.vars.unset);});';
  const { service } = open(text,FLOW,{[CONFIG]:config,[virtualName("data/users.csv")]:"x,user\nexample,Ada"});
  const pos = text.indexOf('["x"]')+2;
  const targets = service.definition(FLOW,pos).targets;
  assert.equal(targets.length,6);
  assert.equal(targets[0].pos,text.indexOf('x = "now"'));
  const doc = service.hover(FLOW,pos)!.documentation;
  for (const pattern of [/local: "demo"/,/acc: "other"/,/Flow override: "flow"/,/CSV column x = "example"/,/GET \/a.*jsonpath/,/Assignment: "now"/]) assert.match(doc,pattern);
  assert.match(service.hover(FLOW,text.indexOf("unset"))!.documentation,/not set anywhere/);
});

test("header hover resolves imported spreads and preserves the winning expression", () => {
  const headers = virtualName("headers.ts");
  const { service, text } = open(body('const values = { ...base, Accept: vu.vars.mime } as const; await vu.get("/", { headers: { ...values } });')+'\nimport {base} from "./headers";', FLOW, {[headers]:'export const base = { Accept:"old", Lang:"en" };'});
  for (const pos of [text.indexOf("values"),text.lastIndexOf("values")]) {
    const hover = service.hover(FLOW,pos)!.documentation;
    assert.match(hover,/Lang: en \(from base\)/);
    assert.match(hover,/Accept: vu.vars.mime/);
    assert.doesNotMatch(hover,/old/);
  }
});

test("code mode suggests quoted HTTP header names and describes them on hover", () => {
  for (const [marked, file, key, insert] of [
    [body('await vu.get("/", { headers: { "Accept": "*/*", | } });'), FLOW, "Accept-Encoding", '"Accept-Encoding": '],
    [body('await vu.get("/", { headers: { "Accept-Enc|": "zstd" } });'), FLOW, "Accept-Encoding", '"Accept-Encoding"'],
    [body('await vu.get("/", { headers: { Auth| } });'), FLOW, "Authorization", '"Authorization": '],
    [body('await vu.get("/", { headers: { "| } });'), FLOW, "Accept", '"Accept": '],
    ['export const browser = { "User-Ag|": "BreakTest" };', virtualName("shared/headers.ts"), "User-Agent", '"User-Agent"'],
  ] as const) {
    const { service, at, text } = open(marked, file);
    const hints = service.complete(file, at, true)!;
    const hint = hints.entries.find(entry => entry.name === key);
    assert.equal(hint?.insertText, insert, marked);
    assert.ok(hint?.documentation);
    assert.ok(!hints.entries.some(entry => entry.name === "Accept") || !marked.includes('"Accept": "*/*"'));
    if (marked.includes('"Accept-Enc|":')) {
      assert.equal(text.slice(hint.replacementSpan!.start, hint.replacementSpan!.start + hint.replacementSpan!.length), '"Accept-Enc"');
    }
  }
  const { service, text } = open(body('await vu.get("/", { headers: { "accept-encoding": "zstd" }, query: { "accept-encoding": "zstd" } });'));
  assert.match(service.hover(FLOW, text.indexOf('accept-encoding'))!.documentation, /compression.*zstd/);
  assert.doesNotMatch(service.hover(FLOW, text.lastIndexOf('accept-encoding'))?.documentation ?? "", /compression/);
  assert.ok(!names(service, FLOW, text.indexOf("zstd") + 2).includes("Accept"));
});

test("the five authoring snippets insert type-correct TypeScript", async () => {
  const { flowSnippets } = await import("../src/lib/ts-editor.ts");
  const { snippet } = await import("@codemirror/autocomplete");
  const service = createTsService(declarations);
  assert.equal(flowSnippets.size, 5);
  for (const [name, template] of flowSnippets) {
    const marked = body(["check", "extract"].includes(name) ? 'await vu.get("/", { | });' : "await vu.|;");
    const at = marked.indexOf("|");
    let state = EditorState.create({doc:marked.replace("|",""),selection:{anchor:at}});
    const target = { get state() { return state; }, dispatch(tr: import("@codemirror/state").Transaction) { state = tr.state; } };
    snippet(template)(target as import("@codemirror/view").EditorView, null, at, at);
    assert.ok(!state.selection.main.empty, name);
    service.setFile(FLOW,state.doc.toString());
    assert.deepEqual(service.diagnostics(FLOW),[],state.doc.toString());
  }
});

test("CSV definitions use the column offset and explicit CSV handles do not set vu.vars", () => {
  const csv = virtualName("users.data");
  const config = '({profiles:{local:{files:[{file:"users.data",delimiter:";"}]}}})';
  const text = body('const rows = csv("other.csv", {variables:["unused"]}); vu.log.info(vu.vars.email, vu.vars.unused);');
  const data = '\uFEFF\nname;"email"\nAda;"x;y"';
  const {service} = open(text,FLOW,{[CONFIG]:config,[csv]:data});
  const target = service.definition(FLOW,text.indexOf("vars.email")+5).targets[0];
  assert.equal(target.file,csv);
  assert.equal(target.pos,data.indexOf('"email"'));
  assert.match(target.label,/email = "x;y".*users.data:2/);
  assert.match(service.hover(FLOW,text.lastIndexOf("unused"))!.documentation,/not set anywhere/);
});

test("shorthand headers resolve the const bound to the shorthand property", () => {
  const {service,text} = open(body('const headers = { Accept: "application/json" }; await vu.get("/", { headers });'));
  assert.equal(service.hover(FLOW,text.lastIndexOf("headers")+1)?.documentation, "Accept: application/json");
});

test("nested extractor and check key completions show the generated schema documentation", () => {
  for (const [options, key, pattern] of [
    ["extract: { token: { | } }", "jsonpath", /JSONPath expression/],
    ["check: { | }", "status", /Accepted status/],
  ] as const) {
    const {service, at} = open(body(`await vu.get("/", { ${options} });`));
    assert.ok(names(service, FLOW, at).includes(key));
    assert.match(service.details(FLOW, at, key)!.documentation, pattern);
  }
});

test("sample accepts an explicit result and optional metadata", () => {
  const { service } = open(body(`vu.sample("Decode", 12.5, false, {status: 422, error: "Missing ID"});`));
  assert.deepEqual(service.diagnostics(FLOW), []);
});
