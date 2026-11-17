import { test } from "node:test";
import assert from "node:assert/strict";
import { parse, parseDocument } from "yaml";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
import { formModel, applyForm } from "../src/lib/typescript-forms.ts";

const source = `import { flow } from "breaktest";
const common = { "user-agent": "bt" };
export default flow({ name: "Recorded" }, async (vu) => {
    await vu.transaction("Login", async () => {
        // the login page
        const page = await vu.get("/login", {
            name: "Login page",
            rec: "r1",
            headers: { ...common, accept: "text/html" },
            extract: { csrf: { css: "input[name=csrf]" } },
            check: { status: 200 },
            after(response, sample) { if (!response.extracted.csrf) sample.fail("no csrf"); },
        });
        await vu.post(\`/session/\${page.extracted.csrf}\`, { json: { user: vu.state.user, remember: true, tries }, query: { t: token } });
        await vu.request("DELETE", "https://other.example/x");
        await vu.sleep({ random: { min: "1s", max: "3s" } });
        await vu.parallel([() => vu.get("/a"), () => vu.get("/b")], { concurrency: 6 });
        await vu.get(url, options);
    });
});`;
const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const nodes = (text: string) => all(typescriptOutline(text).outline);
const pick = (text: string, label: string) => nodes(text).find((n) => n.label === label);
const step = (text: string, label: string) => { const model = formModel(text, pick(text, label))!; return { model, fields: parseDocument(model.yaml).getIn(model.path.map((s) => /^\d+$/.test(s) ? Number(s) : s), false) as any, data: parse(model.yaml).flows.flow.steps[0] }; };
/** A form edit: change the step's plan data and write it back. */
function edit(text: string, label: string, change: (fields: any) => void): string {
  const node = pick(text, label), model = formModel(text, node)!, plan = parse(model.yaml), item = plan.flows.flow.steps[0];
  change(model.kind === "think" ? item : item[model.kind]);
  const doc = parseDocument(model.yaml); doc.setIn(["flows", "flow", "steps", 0], item);
  return applyForm(text, text, node, doc.toString());
}

test("a request written as data is read as plan fields", () => {
  const { data, model } = step(source, "Login page");
  assert.deepEqual(data.request, { path: "/login", name: "Login page", rec: "r1", useHeaders: ["common"], headers: { accept: "text/html" }, extract: { csrf: { css: "input[name=csrf]" } }, assert: [{ status: 200 }] });
  assert.match(model.notes.join(" "), /after the response/);
  const post = step(source, "POST /session/${page.extracted.csrf}").data.request;
  assert.deepEqual(post, { method: "POST", path: "/session/${page.extracted.csrf}", body: { json: { user: "${vu.state.user}", remember: true, tries: "${tries}" } }, query: { t: "${token}" } });
  assert.deepEqual(step(source, "DELETE https://other.example/x").data.request, { method: "DELETE", url: "https://other.example/x" });
  assert.equal(formModel(source, pick(source, "GET url")), null, "computed address and options are code");
});

test("a form edit changes only that option and keeps comments, code and layout", () => {
  const next = edit(source, "Login page", (r) => { r.name = "Open login"; });
  assert.equal(next, source.replace('name: "Login page"', 'name: "Open login"'));
  const header = edit(source, "Login page", (r) => { r.headers.accept = "*/*"; r.headers["x-trace"] = "${vu.id}-1"; });
  assert.ok(header.includes('headers: { ...common, accept: "*/*", "x-trace": `${vu.id}-1` }'));
  assert.ok(header.includes("// the login page") && header.includes('sample.fail("no csrf")'));
  const removed = edit(source, "Login page", (r) => { delete r.rec; delete r.assert; });
  assert.ok(!removed.includes("rec:") && !removed.includes("check:") && removed.includes("after(response, sample)"));
  assert.equal(typescriptOutline(removed).diagnostics.length, 0);
  const added = edit(source, "Login page", (r) => { r.timeout = "5s"; });
  assert.match(added, /check: \{ status: 200 \},\n {12}timeout: "5s",\n {12}after\(response/);
});

test("code values survive an edit of their neighbours", () => {
  const next = edit(source, "POST /session/${page.extracted.csrf}", (r) => { r.body.json.remember = false; r.query.page = 2; });
  assert.ok(next.includes("json: { user: vu.state.user, remember: false, tries }"));
  assert.ok(next.includes("query: { t: token, page: 2 }"));
  const typed = edit(source, "POST /session/${page.extracted.csrf}", (r) => { r.path = "/session/${page.extracted.csrf}/new"; });
  assert.ok(typed.includes("vu.post(`/session/${page.extracted.csrf}/new`,"));
});

test("method, address, checks and extractors", () => {
  assert.ok(edit(source, "Login page", (r) => { r.method = "PUT"; }).includes('await vu.put("/login"'));
  assert.ok(edit(source, "DELETE https://other.example/x", (r) => { r.method = "PATCH"; r.name = "X"; }).includes('vu.request("PATCH", "https://other.example/x", {\n            name: "X",\n        })'));
  const rules = edit(source, "GET /a", (r) => { r.assert = [{ status: 200 }, { contains: "ok" }]; r.extract = { id: { jsonpath: "$.id" } }; });
  assert.ok(rules.includes('() => vu.get("/a", {'));
  assert.equal(typescriptOutline(rules).diagnostics.length, 0);
  assert.deepEqual(step(rules, "GET /a").data.request, { path: "/a", assert: [{ status: 200 }, { contains: "ok" }], extract: { id: { jsonpath: "$.id" } } });
  assert.throws(() => edit(source, "Login page", (r) => { r.before = [{ script: { inline: "x" } }]; }), /Scripts are written in the code/);
});

test("pause, transaction and parallel", () => {
  assert.deepEqual(step(source, "Sleep { random: { min: \"1s\", max: \"3s\" } }").data, { think: { random: { min: "1s", max: "3s" } } });
  assert.ok(edit(source, "Sleep { random: { min: \"1s\", max: \"3s\" } }", (t) => { t.think = "2s"; }).includes('await vu.sleep("2s");'));
  assert.ok(edit(source, "Login", (t) => { t.name = "Sign in"; }).includes('vu.transaction("Sign in", async'));
  assert.throws(() => edit(source, "Login", (t) => { t.delay = "1s"; }), /no delay or pacing/);
  assert.ok(edit(source, "Parallel", (p) => { p.maxConcurrency = 2; }).includes("{ concurrency: 2 }"));
});

test("a stale form is refused", () => {
  const node = pick(source, "Login page"), model = formModel(source, node)!;
  assert.throws(() => applyForm(source + "\n", source, node, model.yaml), /changed/);
});

test("a constant of header texts is a shared header set with a form", () => {
  const text = `const common = { "user-agent": "bt", accept: "*/*" };\nconst limit = { tries: 3 };\n` + source;
  const set = pick(text, "common");
  assert.equal(set.kind, "headerProfile");
  assert.notEqual(nodes(text).find((n) => n.label.startsWith("const limit"))?.kind, "headerProfile");
  const model = formModel(text, set)!;
  assert.deepEqual(parse(model.yaml), { shared: { headers: { common: { "user-agent": "bt", accept: "*/*" } } } });
  const doc = parseDocument(model.yaml); doc.setIn(["shared", "headers", "common", "accept"], "text/html"); doc.setIn(["shared", "headers", "common", "x-new"], "1");
  assert.ok(applyForm(text, text, set, doc.toString()).startsWith(`const common = { "user-agent": "bt", accept: "text/html", "x-new": "1" };\n`));
});

test("values read from vu.vars round-trip through the form unchanged", () => {
  const text = `import { flow } from "breaktest";
export default flow({ name: "Vars" }, async (vu) => {
    await vu.get("/login", { extract: { csrf: { regex: "csrf=(\\\\w+)" } } });
    await vu.get(\`/account/\${vu.vars.csrf ?? ""}\`, {
        query: { token: vu.vars.csrf ?? "" },
        headers: { "x-session": vu.vars["session-id"] ?? "", "x-csrf": vu.vars.csrf },
    });
});`;
  const node = nodes(text).find((n) => n.label.startsWith("GET /account/"));
  assert.ok(node, nodes(text).map((n) => n.label).join(", "));
  const model = formModel(text, node)!;
  const request = parse(model.yaml).flows.flow.steps[0].request;
  assert.deepEqual(request, {
    path: '/account/${vu.vars.csrf ?? ""}',
    query: { token: '${vu.vars.csrf ?? ""}' },
    headers: { "x-session": '${vu.vars["session-id"] ?? ""}', "x-csrf": "${vu.vars.csrf}" },
  });
  assert.equal(applyForm(text, text, node, model.yaml), text);
  const named = edit(text, node.label, (r) => { r.name = "Account"; });
  assert.equal(named, text.replace('"x-csrf": vu.vars.csrf },', '"x-csrf": vu.vars.csrf },\n        name: "Account",'));
});
