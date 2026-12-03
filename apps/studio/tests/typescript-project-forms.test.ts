import { test } from "node:test";
import assert from "node:assert/strict";
import { typescriptOutline, setDefaultTypeScriptProfile, duplicateTypeScriptProfile, nodeFrom } from "../src/lib/typescript-plan.ts";
import { formModel, applyForm } from "../src/lib/typescript-forms.ts";

const source = `import { defineProject, flow, secret } from "breaktest";
const state = () => ({ token: "" });
export const login = flow({
    name: "Login",
    onError: "continue",
    state,
    setup: async (vu) => { vu.state.token = "x"; },
}, async (vu) => {
    await vu.get("/login");
});
export const browse = flow({ name: "Browse", profile: "staging" }, async (vu) => { await vu.get("/"); });
export default defineProject({
    profiles: {
        // the shop under test
        dev: {
            default: true,
            http: { baseUrl: "https://dev.example" },
            headers: { "x-env": "dev" },
            variables: { user: secret("USER") },
        },
        staging: { http: { baseUrl: "https://staging.example" } },
    },
    tests: {
        smoke: {
            duration: "1m",
            profile: "dev",
            order: "sequence",
            flows: [
                { flow: login, loops: 1 },
                { flow: browse, name: "Browsing", stages: [{ users: 10, ramp: "30s", hold: "1m" }] },
            ],
            setup: [login],
        },
    },
});`;
const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const pick = (text: string, kind: string, label: string) => all(typescriptOutline(text).outline).find((n) => n.kind === kind && n.label === label);
const data = (text: string, kind: string, label: string) => { const model = formModel(text, pick(text, kind, label))!; return { model, item: structuredClone((model.data as any)[model.path[0]][model.path[1]]) }; };
/** A form edit: change the plan data of the item and write it back. */
function edit(text: string, kind: string, label: string, change: (item: any) => void): string {
  const node = pick(text, kind, label), { model, item } = data(text, kind, label), plan = structuredClone(model.data) as any;
  change(item);
  plan[model.path[0]][model.path[1]] = item;
  return applyForm(text, text, node, plan);
}
const clean = (text: string) => assert.equal(typescriptOutline(text).diagnostics.length, 0, text);

test("a flow is read as name, error handling and profile; its code is left to the code", () => {
  const { model, item } = data(source, "flow", "Login");
  assert.equal(model.kind, "flow");
  assert.deepEqual(model.path, ["flows", "login"]);
  assert.deepEqual(item, { name: "Login", onError: "continue" });
  assert.match(model.notes.join(" "), /`state`, `setup` are code/);
  assert.deepEqual(data(source, "flow", "Browse").item, { name: "Browse", profile: "staging" });
  // The profiles with their settings written as data; computed ones as their code.
  assert.deepEqual(model.plan, { profiles: { dev: { default: true, http: { baseUrl: "https://dev.example" }, headers: { "x-env": "dev" }, variables: { user: '${secret("USER")}' } }, staging: { http: { baseUrl: "https://staging.example" } } } });
});

test("a flow form edit changes only that member and leaves state, setup and layout", () => {
  const renamed = edit(source, "flow", "Login", (f) => { f.name = "Sign in"; });
  assert.equal(renamed, source.replace('name: "Login"', 'name: "Sign in"'));
  const calmer = edit(source, "flow", "Login", (f) => { delete f.onError; });
  clean(calmer);
  assert.equal(calmer, source.replace('    onError: "continue",\n', ""));
  const profiled = edit(source, "flow", "Login", (f) => { f.profile = "dev"; });
  clean(profiled);
  assert.ok(profiled.includes('profile: "dev"') && profiled.includes("setup: async (vu) => { vu.state.token = \"x\"; },") && profiled.includes("    state,\n"));
  const other = edit(source, "flow", "Browse", (f) => { f.onError = "stop"; delete f.profile; });
  clean(other);
  assert.ok(other.includes('flow({ name: "Browse", onError: "stop" }'), other);
  assert.equal(applyForm(source, source, pick(source, "flow", "Login"), formModel(source, pick(source, "flow", "Login"))!.data), source);
  assert.throws(() => edit(source, "flow", "Login", (f) => { f.name = ""; }), /needs a name/);
});

test("a flow of which the options are not an object is edited as code", () => {
  const code = `const options = { name: "X" };\nexport default flow(options, async (vu) => {});`;
  assert.equal(formModel(code, pick(code, "flow", "Flow")), null);
});

test("a test is read as the plan form expects it, with the flow as its name", () => {
  const { model, item } = data(source, "test", "smoke");
  assert.equal(model.kind, "test");
  assert.deepEqual(model.path, ["tests", "smoke"]);
  assert.equal(item.duration, "1m");
  assert.equal(item.order, "sequence");
  assert.deepEqual(item.flows, [{ flow: "login", loops: 1 }, { flow: "browse", name: "Browsing", stages: [{ users: 10, ramp: "30s", hold: "1m" }] }]);
  assert.deepEqual(item.setup, ["${login}"], "other flow references are shown as code");
});

test("test and flow user caps round-trip independently through the test editor", () => {
  const capped = edit(source, "test", "smoke", t => { t.maxUsers = 6; t.flows[1].maxUsers = 4; });
  const { item } = data(capped, "test", "smoke");
  assert.equal(item.maxUsers, 6);
  assert.equal(item.flows[1].maxUsers, 4);
  const cleared = edit(capped, "test", "smoke", t => { delete t.maxUsers; });
  const saved = data(cleared, "test", "smoke").item;
  assert.equal(saved.maxUsers, undefined);
  assert.equal(saved.flows[1].maxUsers, 4);
});

test("a flow entry's own profile is written next to its flow and read back", () => {
  const picked = edit(source, "test", "smoke", t => { t.flows[1].profile = "staging"; });
  assert.equal(data(picked, "test", "smoke").item.flows[1].profile, "staging");
  assert.equal(data(picked, "test", "smoke").item.flows[0].profile, undefined);
  const back = edit(picked, "test", "smoke", t => { delete t.flows[1].profile; });
  assert.equal(back, source);
});

test("a test form edit changes only what changed; a flow stays an identifier", () => {
  assert.equal(edit(source, "test", "smoke", (t) => { t.duration = "5m"; }), source.replace('duration: "1m"', 'duration: "5m"'));
  assert.equal(edit(source, "test", "smoke", (t) => { t.flows[1].stages[0].users = 20; }), source.replace("users: 10", "users: 20"));
  const swapped = edit(source, "test", "smoke", (t) => { t.flows[0].flow = "browse"; });
  assert.equal(swapped, source.replace("{ flow: login, loops: 1 }", "{ flow: browse, loops: 1 }"));
  const added = edit(source, "test", "smoke", (t) => { t.flows.push({ flow: "login", users: 3 }); });
  clean(added);
  assert.ok(added.includes("{ flow: login, users: 3 }"), added);
  assert.ok(added.includes("setup: [login],") && added.includes('{ flow: browse, name: "Browsing"'));
  const dropped = edit(source, "test", "smoke", (t) => { delete t.order; });
  clean(dropped);
  assert.equal(dropped, source.replace('            order: "sequence",\n', ""));
  assert.throws(() => edit(source, "test", "smoke", (t) => { t.flows[0].flow = "not a name"; }), /cannot be written as the flow/);
  assert.throws(() => edit(source, "test", "smoke", (t) => { t.flows[0].flow = "default"; }), /cannot be written/);
});

test("a profile is read and written back as plan data, keeping code values and comments", () => {
  const { model, item } = data(source, "profile", "dev");
  assert.equal(model.kind, "profile");
  assert.deepEqual(model.path, ["profiles", "dev"]);
  assert.deepEqual(item, { default: true, http: { baseUrl: "https://dev.example" }, headers: { "x-env": "dev" }, variables: { user: '${secret("USER")}' } });
  assert.equal(edit(source, "profile", "dev", (p) => { p.http.baseUrl = "https://dev2.example"; }), source.replace("https://dev.example", "https://dev2.example"));
  const headed = edit(source, "profile", "dev", (p) => { p.headers.accept = "text/html"; });
  clean(headed);
  assert.ok(headed.includes('"x-env": "dev"') && headed.includes('"accept": "text/html"') && headed.includes('secret("USER")') && headed.includes("// the shop under test"));
  const withHeaders = edit(source, "profile", "staging", (p) => { p.headers = { Accept: "*/*" }; });
  clean(withHeaders);
  assert.ok(withHeaders.includes('headers: { "Accept": "*/*" }'), withHeaders);
  const added = edit(source, "profile", "staging", (p) => { p.variables = { who: "me" }; p.http.responseTimeout = "10s"; });
  clean(added);
  assert.ok(added.includes('who: "me"') && added.includes('responseTimeout: "10s"'), added);
  const marked = edit(source, "profile", "staging", (p) => { p.default = true; });
  assert.ok(marked.includes('baseUrl: "https://staging.example" }, default: true }'), marked);
});

test("a stale file or a computed member is refused or left alone", () => {
  assert.throws(() => applyForm(source + "\n", source, pick(source, "test", "smoke"), formModel(source, pick(source, "test", "smoke"))!.data), /changed/);
  const computed = source.replace('duration: "1m"', "...base, duration: \"1m\"");
  const { model } = data(computed, "test", "smoke");
  assert.match(model.notes.join(" "), /Settings from `base`/);
  const next = edit(computed, "test", "smoke", (t) => { t.profile = "staging"; });
  assert.ok(next.includes("...base") && next.includes('profile: "staging"'));
});

const profiles = `import { defineProject, secret } from "breaktest";
export default defineProject({
    profiles: {
        // the shop under test
        dev: {
            default: true, // used unless told otherwise
            http: { baseUrl: "https://dev.example" },
            variables: { user: secret("USER") },
        },
        "us-east": { http: { baseUrl: "https://us.example" } }, // the other one
        empty: {},
        "us-east-copy": { default: false },
    },
});`;
const profile = (text: string, label: string) => typescriptOutline(text).outline.find((n) => n.kind === "profile" && n.label === label)!;
const defaults = (text: string) => typescriptOutline(text).outline.filter((n) => n.kind === "profile" && n.detail === "default").map((n) => n.label);

test("a profile marked default shows it in the outline", () => {
  assert.deepEqual(defaults(profiles), ["dev"]);
});

test("a profile is set as the default one: first property, the mark taken off the others", () => {
  const next = setDefaultTypeScriptProfile(profiles, profiles, profile(profiles, "us-east"));
  assert.equal(typescriptOutline(next).diagnostics.length, 0);
  assert.deepEqual(defaults(next), ["us-east"]);
  assert.ok(next.includes('"us-east": { default: true, http: { baseUrl: "https://us.example" } }, // the other one'));
  // The old default keeps its other properties, its comments and its layout.
  assert.ok(next.includes("        // the shop under test\n        dev: {\n            http: { baseUrl"));
  assert.ok(!next.includes("used unless told otherwise"), "the comment on the removed mark goes with it");
  assert.equal(setDefaultTypeScriptProfile(next, next, profile(next, "us-east")), next);
  const empty = setDefaultTypeScriptProfile(profiles, profiles, profile(profiles, "empty"));
  assert.ok(empty.includes("empty: { default: true },") && defaults(empty).join() === "empty");
  const flagged = setDefaultTypeScriptProfile(profiles, profiles, profile(profiles, "us-east-copy"));
  assert.ok(flagged.includes('"us-east-copy": { default: true }') && defaults(flagged).join() === "us-east-copy");
  const multi = setDefaultTypeScriptProfile(next, next, profile(next, "dev"));
  assert.ok(multi.includes("        dev: {\n            default: true,\n            http:") && defaults(multi).join() === "dev");
  assert.throws(() => setDefaultTypeScriptProfile(profiles, "other", profile(profiles, "dev")), /changed since/);
});

test("a profile is duplicated after itself under a free name, without the default mark", () => {
  const { text, at } = duplicateTypeScriptProfile(profiles, profiles, profile(profiles, "dev"));
  assert.equal(typescriptOutline(text).diagnostics.length, 0);
  assert.ok(text.includes('        },\n        "dev-copy": {\n            http: { baseUrl: "https://dev.example" },\n            variables: { user: secret("USER") },\n        },\n        "us-east"'), text);
  assert.equal(text.slice(at, at + 10), '"dev-copy"');
  assert.deepEqual(defaults(text), ["dev"]);
  assert.equal(nodeFrom(typescriptOutline(text).outline, "", at, "profile")?.label, "dev-copy");
  // Taken names count up; the last property has no comma to follow; a comment stays with its profile.
  const second = duplicateTypeScriptProfile(profiles, profiles, profile(profiles, "us-east")).text;
  assert.ok(second.includes('"us-east-copy-2": { http: { baseUrl: "https://us.example" } },\n        empty'), second);
  assert.ok(second.includes("// the other one\n        \"us-east-copy-2\""));
  const last = duplicateTypeScriptProfile(profiles, profiles, profile(profiles, "us-east-copy")).text;
  assert.ok(last.includes('"us-east-copy": { default: false },\n        "us-east-copy-copy": {},\n    },'), last);
  const flat = `export default defineProject({ profiles: { a: { http: {} }, b: {} } });`;
  const one = duplicateTypeScriptProfile(flat, flat, profile(flat, "b"));
  assert.equal(one.text, `export default defineProject({ profiles: { a: { http: {} }, b: {}, "b-copy": {} } });`);
  assert.equal(duplicateTypeScriptProfile(flat, flat, profile(flat, "a")).text, `export default defineProject({ profiles: { a: { http: {} }, "a-copy": { http: {} }, b: {} } });`);
  assert.throws(() => duplicateTypeScriptProfile(profiles, profiles, { ...profile(profiles, "dev"), kind: "test" }), /Select a profile/);
});

test("a profile that is not an object literal is refused for both edits", () => {
  const code = `const base = {};\nexport default defineProject({ profiles: { a: base, b: { default: true } } });`;
  assert.throws(() => duplicateTypeScriptProfile(code, code, profile(code, "a")), /not written as an object/);
  assert.throws(() => setDefaultTypeScriptProfile(code, code, profile(code, "a")), /not written as an object/);
  // Setting the one that is an object still works; the code one is left alone.
  assert.equal(setDefaultTypeScriptProfile(code, code, profile(code, "b")), code);
});
