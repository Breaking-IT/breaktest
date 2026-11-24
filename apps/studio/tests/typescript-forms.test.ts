import { test } from "node:test";
import assert from "node:assert/strict";
import { getIn, setIn } from "../src/lib/form-value.ts";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
import { formModel, applyForm } from "../src/lib/typescript-forms.ts";

const source = `import { flow } from "breaktest";
const common = { "user-agent": "bt" };
export default flow({ name: "Recorded" }, async (vu) => {
    await vu.transaction("Login", async () => {
        // the login page
        const page = await vu.get("/login", {
            name: "Login page",
            id: "r1",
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
const step = (text: string, label: string) => { const model = formModel(text, pick(text, label))!; return { model, fields: getIn(model.data, model.path) as any, data: (model.data as any) }; };
/** A form edit: change the step's plan data and write it back. */
function edit(text: string, label: string, change: (fields: any) => void): string {
  const node = pick(text, label), model = formModel(text, node)!, plan = structuredClone(model.data) as any, item = plan;
  change(model.kind === "think" ? item : item[model.kind]);
  return applyForm(text, text, node, plan);
}

test("a request written as data is read as plan fields", () => {
  const { data, model } = step(source, "Login page");
  assert.deepEqual(data.request, { path: "/login", name: "Login page", id: "r1", useHeaders: ["common"], headers: { accept: "text/html" }, extract: { csrf: { css: "input[name=csrf]" } }, assert: [{ status: 200 }] });
  assert.match(model.notes.join(" "), /after the response/);
  const post = step(source, "POST /session/${page.extracted.csrf}").data.request;
  assert.deepEqual(post, { method: "POST", path: "/session/${page.extracted.csrf}", body: { json: { user: "${vu.state.user}", remember: true, tries: "${tries}" } }, query: { t: "${token}" } });
  assert.deepEqual(step(source, "DELETE https://other.example/x").data.request, { method: "DELETE", url: "https://other.example/x" });
  assert.equal(formModel(source, pick(source, "GET url")), null, "computed address and options are code");
});

test("preflight suffix edits preserve custom and empty suffixes", () => {
  const custom = edit(source, "Login page", r => { r.preflight = true; r.preflightSuffix = "_options"; });
  assert.equal(step(custom, "Login page").fields.preflightSuffix, "_options");
  const combined = edit(custom, "Login page", r => { r.preflightSuffix = ""; });
  assert.equal(step(combined, "Login page").fields.preflightSuffix, "");
});

test("a form edit changes only that option and keeps comments, code and layout", () => {
  const next = edit(source, "Login page", (r) => { r.name = "Open login"; });
  assert.equal(next, source.replace('name: "Login page"', 'name: "Open login"'));
  const header = edit(source, "Login page", (r) => { r.headers.accept = "*/*"; r.headers["x-trace"] = "${vu.id}-1"; });
  assert.ok(header.includes('headers: { ...common, "accept": "*/*", "x-trace": `${vu.id}-1` }'), header);
  assert.ok(header.includes("// the login page") && header.includes('sample.fail("no csrf")'));
  const removed = edit(source, "Login page", (r) => { delete r.id; delete r.assert; });
  assert.ok(!removed.includes("id:") && !removed.includes("check:") && removed.includes("after(response, sample)"));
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
  assert.deepEqual(step(source, "Sleep").data, { think: { random: { min: "1s", max: "3s" } } });
  assert.ok(edit(source, "Sleep", (t) => { t.think = "2s"; }).includes('await vu.sleep("2s");'));
  assert.ok(edit(source, "Login", (t) => { t.name = "Sign in"; }).includes('vu.transaction("Sign in", async'));
  assert.throws(() => edit(source, "Login", (t) => { t.delay = "1s"; }), /no delay or pacing/);
  assert.ok(edit(source, "Parallel", (p) => { p.maxConcurrency = 2; }).includes("{ concurrency: 2 }"));
});

test("a stale form is refused", () => {
  const node = pick(source, "Login page"), model = formModel(source, node)!;
  assert.throws(() => applyForm(source + "\n", source, node, model.data), /changed/);
});

test("a constant of header texts is a shared header set with a form", () => {
  const text = `const common = { "user-agent": "bt", accept: "*/*" };\nconst limit = { tries: 3 };\n` + source;
  const set = pick(text, "common");
  assert.equal(set.kind, "headerProfile");
  assert.notEqual(nodes(text).find((n) => n.label.startsWith("const limit"))?.kind, "headerProfile");
  const model = formModel(text, set)!;
  assert.deepEqual(model.data, { shared: { headers: { common: { "user-agent": "bt", accept: "*/*" } } } });
  const edited = setIn(setIn(model.data, ["shared", "headers", "common", "accept"], "text/html"), ["shared", "headers", "common", "x-new"], "1");
  assert.ok(applyForm(text, text, set, edited).startsWith(`const common = { "user-agent": "bt", "accept": "text/html", "x-new": "1" };\n`));
});

test("values read from vu.vars round-trip through the form unchanged, with and without a fallback", () => {
  const plain = `import { flow } from "breaktest";
export default flow({ name: "Vars" }, async (vu) => {
    await vu.get(\`/account/\${vu.vars.csrf}\`, {
        query: { token: vu.vars.csrf },
        headers: { ...apiHeaders, "x-session": vu.vars["session-id"], "x-csrf": vu.vars.csrf },
    });
    await vu.sleep({ random: { min: vu.vars.thinkMin, max: vu.vars.thinkMax } });
});`;
  const get = nodes(plain).find((n) => n.label.startsWith("GET /account/"));
  assert.ok(get, nodes(plain).map((n) => n.label).join(", "));
  const read = formModel(plain, get)!;
  assert.deepEqual((read.data as any).request, {
    path: "/account/${vu.vars.csrf}",
    query: { token: "${vu.vars.csrf}" },
    useHeaders: ["apiHeaders"],
    headers: { "x-session": '${vu.vars["session-id"]}', "x-csrf": "${vu.vars.csrf}" },
  });
  assert.equal(applyForm(plain, plain, get, read.data), plain);
  const pause = nodes(plain).find((n) => n.label === "Sleep");
  const think = formModel(plain, pause)!;
  assert.deepEqual((think.data as any), { think: { random: { min: "${vu.vars.thinkMin}", max: "${vu.vars.thinkMax}" } } });
  assert.equal(applyForm(plain, plain, pause, think.data), plain);
  // An edit next to them keeps them as they are.
  const renamed = edit(plain, get.label, (r) => { r.name = "Account"; });
  assert.equal(renamed, plain.replace("\n        query:", '\n        name: "Account",\n        query:'));
  const longer = edit(plain, pause.label, (t) => { t.think.random.max = "${vu.vars.thinkLong}"; });
  assert.ok(longer.includes("await vu.sleep({ random: { min: vu.vars.thinkMin, max: vu.vars.thinkLong } });"), longer);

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
  const request = (model.data as any).request;
  assert.deepEqual(request, {
    path: '/account/${vu.vars.csrf ?? ""}',
    query: { token: '${vu.vars.csrf ?? ""}' },
    headers: { "x-session": '${vu.vars["session-id"] ?? ""}', "x-csrf": "${vu.vars.csrf}" },
  });
  assert.equal(applyForm(text, text, node, model.data), text);
  const named = edit(text, node.label, (r) => { r.name = "Account"; });
  // A new name goes first, where the recorder writes it.
  assert.equal(named, text.replace("\n        query:", '\n        name: "Account",\n        query:'));
});

const flowWith = (...steps: string[]) => `import { flow } from "breaktest";\nexport default flow({ name: "O" }, async (vu) => {\n${steps.map((s) => `    ${s}`).join("\n")}\n});`;

test("a new option goes where the recorder writes it, before the first option that comes later", () => {
  const text = flowWith(`await vu.get("/a", {\n        name: "A",\n        extract: { t: { regex: "x" } },\n        check: { status: 200 },\n    });`);
  const next = edit(text, "A", (f) => { f.headers = { accept: "x" }; f.query = { q: "1" }; f.id = "r1"; });
  assert.ok(next.includes(`        name: "A",\n        id: "r1",\n        query: { q: "1" },\n        headers: { "accept": "x" },\n        extract:`), next);
  const body = edit(text, "A", (f) => { f.body = { json: { a: 1 } }; });
  assert.ok(body.includes(`        name: "A",\n        json: { a: 1 },\n        extract:`), body);
  const asserted = edit(flowWith(`await vu.get("/a", { name: "A", headers: { a: "b" } });`), "A", (f) => { f.assert = [{ status: 200 }]; });
  assert.ok(asserted.includes(`{ name: "A", headers: { a: "b" }, check: [{ status: 200 }] }`), asserted);
});

test("the option order keeps existing options, spreads, computed and unknown options where they are", () => {
  const text = flowWith(`await vu.get("/a", {\n        ...base,\n        timeout: 5,\n        // what must come back\n        check: { status: 200 },\n        [dynamic]: 1,\n        after(response, sample) { sample.fail("x"); },\n    });`);
  const next = edit(text, "GET /a", (f) => { f.name = "Named"; f.extract = { t: { regex: "x" } }; f.headers = { a: "b" }; });
  assert.ok(next.includes(`        ...base,\n        timeout: 5,\n        name: "Named",\n        headers: { "a": "b" },\n        extract: { t: { regex: "x" } },\n        // what must come back\n        check: { status: 200 },\n        [dynamic]: 1,\n        after(response, sample)`), next);
  // Options that only an `after` or nothing follows go at the end of the written ones, before `after`.
  const tail = edit(flowWith(`await vu.get("/b", { name: "B", ...base, after(r, s) {} });`), "B", (f) => { f.assert = [{ status: 200 }]; });
  assert.ok(tail.includes(`{ name: "B", ...base, check: [{ status: 200 }], after(r, s) {} }`), tail);
  // With nothing to go before, a new option follows the code that is there.
  const end = edit(flowWith(`await vu.get("/c", { ...base });`), "GET /c", (f) => { f.name = "C"; });
  assert.ok(end.includes(`{ ...base, name: "C" }`), end);
  // The options of a request that had none are written in order too.
  const fresh = edit(flowWith(`await vu.get("/d");`), "GET /d", (f) => { f.assert = [{ status: 200 }]; f.headers = { a: "b" }; f.name = "D"; f.query = { q: "1" }; });
  assert.ok(fresh.indexOf("name:") < fresh.indexOf("query:") && fresh.indexOf("query:") < fresh.indexOf("headers:") && fresh.indexOf("headers:") < fresh.indexOf("check:"), fresh);
});

test("a new option that is added with another change keeps single-line and trailing-comma layouts", () => {
  const trailing = flowWith(`await vu.get("/e", {\n        name: "E",\n        check: { status: 200 }, // ok\n    });`);
  const next = edit(trailing, "E", (f) => { f.headers = { a: "b" }; f.assert = [{ status: 200 }, { status: 201 }]; });
  assert.ok(next.includes(`        name: "E",\n        headers: { "a": "b" },\n        check:`), next);
  assert.ok(next.includes("// ok"));
  assert.equal(typescriptOutline(next).diagnostics.length, 0);
});

test("a header set that builds on another is a header set; its form edits its own headers and keeps the spread", () => {
  const text = `import { flow } from "breaktest";
const browserHeaders = { "user-agent": "bt" };
const apiHeaders = { ...browserHeaders, "accept": "*/*" };
const fromHome = { "referer": "https://shop.test/" };
export default flow({ name: "Layers" }, async (vu) => {
    await vu.get("/api/a", { headers: { ...fromHome, ...apiHeaders } });
});`;
  const set = pick(text, "apiHeaders");
  assert.equal(set?.kind, "headerProfile");
  const model = formModel(text, set)!;
  assert.deepEqual(model.data, { shared: { headers: { apiHeaders: { accept: "*/*" } } } });
  assert.match(model.notes.join(" "), /browserHeaders/);
  assert.ok(applyForm(text, text, set, setIn(model.data, ["shared", "headers", "apiHeaders", "accept"], "application/json")).includes(`const apiHeaders = { ...browserHeaders, "accept": "application/json" };\n`));
  // The request reads both sets, in order.
  assert.deepEqual(step(text, "GET /api/a").data.request, { path: "/api/a", useHeaders: ["fromHome", "apiHeaders"] });
});

test("a single check written as an object stays an object when the form edits it", async () => {
  const { typescriptOutline } = await import("../src/lib/typescript-plan.ts");
  const { formModel, applyForm } = await import("../src/lib/typescript-forms.ts");
  const text = 'import { flow } from "breaktest";\nexport default flow({}, async (vu) => {\n    await vu.get("/x", { check: { status: 200 } });\n});\n';
  const find = (nodes: any[]): any => nodes.map((n) => n.kind === "request" ? n : find(n.children)).find(Boolean);
  const node = find(typescriptOutline(text).outline as any[]);
  const data = formModel(text, node)!.data;
  const assertAt = ["request", "assert"];
  const one = applyForm(text, text, node, setIn(data, [...assertAt, 0, "status"], 201));
  assert.ok(one.includes("check: { status: 201 }"), one);
  const two = applyForm(text, text, node, setIn(data, [...assertAt, 1], { contains: "ok" }));
  assert.ok(/check: \[/.test(two), two);
});

test("an extractor of all matches round-trips through the form", () => {
  const rules = edit(source, "GET /a", (r) => { r.extract = { items: { jsonpath: "$.items[*].id", which: "all" } }; });
  assert.ok(rules.includes('extract: { items: { jsonpath: "$.items[*].id", which: "all" } }'), rules);
  assert.equal(typescriptOutline(rules).diagnostics.length, 0);
  assert.deepEqual(step(rules, "GET /a").data.request.extract, { items: { jsonpath: "$.items[*].id", which: "all" } });
  const again = edit(rules, "GET /a", (r) => { r.name = "A"; });
  assert.deepEqual(step(again, "A").data.request.extract, { items: { jsonpath: "$.items[*].id", which: "all" } });
});

test("request defaults use the flow's validation profile and HTTP overrides without writing them to the request", () => {
  const text = source.replace('name: "Recorded"', 'name: "Recorded", profile: "staging", overrides: {http: {followRedirects: true}}');
  const config = 'export default defineProject({ profiles: { local: { default:true, http:{responseTimeout:"5s"} }, staging:{http:{responseTimeout:"24s", keepAlive:true, followRedirects:false}} } });';
  const request = pick(text, "Login page");
  const model = formModel(text, request, {config})!;
  assert.deepEqual(model.requestDefaults, {timeout:"24s", followRedirects:true});
  assert.equal(getIn(model.data, [...model.path, "timeout"]), undefined);
  assert.equal(applyForm(text, text, request, model.data), text);
});

test("renaming a DNS override writes a quoted hostname and preserves the literal target", () => {
  const text='export default defineProject({profiles:{local:{http:{hosts:{host:"1.2.3.4"}}}}});';
  const node=typescriptOutline(text).outline.find(n=>n.kind==="profile")!;
  const form=formModel(text,node)!;
  const result=applyForm(text,text,node,setIn(form.data,[...form.path,"http","hosts"],{"benchmark.example":"1.2.3.4"}));
  assert.match(result,/"benchmark\.example":"1\.2\.3\.4"/);
});

test("adding a flow override preserves an overrides object composed with a spread", () => {
  const text = source.replace('name: "Recorded"', 'name: "Recorded", overrides: { ...sharedOverrides }');
  const node = pick(text, "Recorded");
  const model = formModel(text, node)!;
  const next = setIn(model.data, [...model.path, "overrides", "http", "followRedirects"], false);
  assert.throws(() => applyForm(text, text, node, next), /computes its overrides/);
});
