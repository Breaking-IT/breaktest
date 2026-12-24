// A native call inside a code statement (`const request = (await vu.udpReceive(…)).text();`) is
// shown as its sampler, with a note of the code around it; a form edit changes only the call's
// arguments.
import { test } from "node:test";
import assert from "node:assert/strict";
import type { OutlineNode } from "../src/lib/backend.ts";
import { addTypeScriptResponseRule, controlFields, editControlField, moveTypeScriptStep, removeTypeScriptStep, typescriptOutline, wrapperCode } from "../src/lib/typescript-plan.ts";
import { applyForm, formModel } from "../src/lib/typescript-forms.ts";
import { editUdpField, udpFields, type Mode } from "../src/lib/udp-form.ts";

const flow = (body: string) => `export default flow({}, async vu => {\n${body}\n});`;
const steps = (text: string): OutlineNode[] => {
  const checked = typescriptOutline(text);
  assert.deepEqual(checked.diagnostics, []);
  return checked.outline[0].children;
};
const only = (text: string) => steps(text)[0];
const shape = (node: OutlineNode) => ({ kind: node.kind, label: node.label, wrapper: node.wrapper });
function udp(text: string, node = only(text)) {
  const fields = udpFields(text, node);
  const field = (key: string) => fields.find(f => f.key === key)!;
  return { fields, field, set: (key: string, mode: Mode, input?: string) => editUdpField(text, node, field(key), mode, input) };
}

const SIP = `  const timeout = Math.max(1, Math.min(250, deadline - Date.now()));
  // The next request from the caller.
  const request = (await vu.udpReceive({ name: "Wait for SIP request", socketId: phone.socketId, timeout: \`\${timeout}ms\`, failOnTimeout: false })).text(); // INVITE, ACK or BYE
  if (!/^(INVITE|ACK|BYE) /.test(request)) continue;`;

test("a sampler in a declaration with a chain on its result is its sampler", () => {
  const text = flow(SIP), [before, receive, after] = steps(text);
  assert.equal(before.kind, "code");
  assert.deepEqual(shape(receive), { kind: "udpReceive", label: "Wait for SIP request", wrapper: "→ request · .text()" });
  assert.equal(after.kind, "if");
  assert.equal(wrapperCode(text, receive), "const request = (await vu.udpReceive(…)).text();");
  const f = udp(text, receive);
  assert.equal(f.field("name").input, "Wait for SIP request");
  assert.equal(f.field("socketId").code, "phone.socketId");
  assert.equal(f.field("failOnTimeout").input, "false");
  // Options the code leaves out are offered too.
  for (const key of ["response", "match", "closeSocket"]) assert.equal(f.field(key).code, undefined);
});

test("a form edit of a wrapped sampler changes only the call's options", () => {
  const text = flow(SIP), receive = steps(text)[1];
  const added = udp(text, receive).set("closeSocket", "boolean", "true");
  assert.equal(added, text.replace("failOnTimeout: false })", "failOnTimeout: false, closeSocket: true })"));
  const changed = udp(added, steps(added)[1]).set("failOnTimeout", "boolean", "true");
  assert.equal(changed, added.replace("failOnTimeout: false", "failOnTimeout: true"));
  const removed = udp(changed, steps(changed)[1]).set("closeSocket", "boolean");
  assert.equal(removed, text.replace("failOnTimeout: false", "failOnTimeout: true"));
  // The wrapper, the comments and the other statements are as they were.
  for (const kept of ["const request = (await vu.udpReceive({", "})).text(); // INVITE, ACK or BYE", "// The next request from the caller.", "const timeout = Math.max("])
    assert.ok(removed.includes(kept), kept);
  assert.deepEqual(shape(steps(removed)[1]), { kind: "udpReceive", label: "Wait for SIP request", wrapper: "→ request · .text()" });
});

test("declaration, await, assignment, return and chain wrappers of each sampler", () => {
  const cases: [string, string, string, string | undefined][] = [
    [`const page = await vu.get("/login", { name: "Login" });`, "request", "Login", "→ page"],
    [`await vu.get("/plain", { name: "Plain" });`, "request", "Plain", undefined],
    [`const status = (await vu.post("/x", { name: "Post" })).status;`, "request", "Post", "→ status · .status"],
    [`page = await vu.request("PATCH", "/y");`, "request", "PATCH /y", "→ page"],
    [`vu.vars.body = (await vu.get("/z", { name: "Z" })).body!;`, "request", "Z", "→ vu.vars.body · .body!"],
    [`const data = await vu.get("/j", { name: "J" }).then(r => r.json());`, "request", "J", "→ data · .then(…)"],
    [`const first = (await vu.get("/k", { name: "K" })).json()?.items[0];`, "request", "K", "→ first · .json()?.items[0]"],
    [`const typed = (await vu.get("/t", { name: "T" })) as Response;`, "request", "T", "→ typed · as Response"],
    [`const sent = await vu.udpSend({ name: "Ping", host: "h", port: 1, payload: "p" });`, "udpSend", "Ping", "→ sent"],
    [`const reply = (await vu.wsReceive({ name: "Reply", socketId: "s" })).text();`, "wsReceive", "Reply", "→ reply · .text()"],
    [`const ack = (await vu.wsSend({ socketId: "s", payload: "x" })).text();`, "wsSend", "WebSocket Send", "→ ack · .text()"],
    [`const event = (await vu.sseReceive({ name: "Tick", socketId: "f" })).data;`, "sseReceive", "Tick", "→ event · .data"],
    [`const socket = await vu.wsConnect({ socketId: "s", url: "ws://x/" });`, "wsConnect", "WebSocket Connect", "→ socket"],
    [`const metric = vu.sample("Lookup", 12);`, "custom", "Lookup", "→ metric"],
  ];
  for (const [code, kind, label, wrapper] of cases) {
    assert.deepEqual(shape(only(flow(`  ${code}`))), { kind, label, wrapper }, code);
  }
  // Inside a function the result is returned.
  const fn = typescriptOutline(`async function lookup(vu) {\n  return (await vu.get("/r", { name: "R" })).json();\n}`).outline[0].children[0];
  assert.deepEqual(shape(fn), { kind: "request", label: "R", wrapper: "return · .json()" });
});

test("code the wrapper form cannot support stays code", () => {
  for (const code of [
    `logs.info((await vu.get("/a")).status);`, // an argument
    `const total = 1 + (await vu.get("/b")).body.length;`, // an operand
    `const ok = (await vu.get("/c")).status === 200;`,
    `const a = 1, b = await vu.get("/d");`, // two declarations
    `const n = (await vu.parallel([vu.get("/")])).length;`, // a chain on a controller
    `total += (await vu.get("/e")).body.length;`,
    `const value = vu.vars.token.trim();`,
  ]) assert.equal(only(flow(`  ${code}`)).kind, "code", code);
  // A call of a function of the project is still that call.
  assert.equal(only(flow(`  const user = await login(vu);`)).kind, "call");
});

test("a wrapped request's form edits only the options, and response rules go into them", () => {
  const text = flow(`  // the profile
  const profile = (await vu.get("/me", {
    name: "Profile",
    check: { status: 200 }, // must be signed in
  })).json() as Profile;
  logs.info(profile.id);`);
  const node = only(text);
  assert.deepEqual(shape(node), { kind: "request", label: "Profile", wrapper: "→ profile · .json() as Profile" });
  const model = formModel(text, node)!;
  assert.equal(model.kind, "request");
  const plan = structuredClone(model.data) as { request: Record<string, unknown> };
  plan.request.timeout = "5s";
  plan.request.name = "My profile";
  const edited = applyForm(text, text, node, plan);
  assert.equal(edited, text.replace(`name: "Profile",`, `name: "My profile",`).replace(`signed in\n`, `signed in\n    timeout: "5s",\n`));
  const ruled = addTypeScriptResponseRule(edited, edited, only(edited), { kind: "extract", name: "id", value: { jsonPath: "$.id" }, label: "id" } as never);
  assert.ok(ruled.text.includes(`extract: { id: { jsonPath: "$.id" } }`));
  assert.ok(ruled.text.includes(`})).json() as Profile;\n  logs.info(profile.id);`));
  assert.equal(typescriptOutline(ruled.text).diagnostics.length, 0);
});

test("a wrapped custom sampler keeps its control fields", () => {
  const text = flow(`  const metric = vu.sample("Lookup", 12);`), node = only(text);
  assert.equal(controlFields(text, node)[0].value, "Lookup");
  assert.equal(editControlField(text, node, "Response time (ms)", "30"), text.replace("12", "30"));
});

test("a wrapped step moves and is removed with its statement", () => {
  const text = flow(`  await vu.get("/first", { name: "First" });
  const reply = (await vu.udpReceive({ name: "Reply", socketId: "s" })).text();`);
  const [first, reply] = steps(text);
  const moved = moveTypeScriptStep(text, text, reply, first, "before").text;
  assert.deepEqual(steps(moved).map(shape), [
    { kind: "udpReceive", label: "Reply", wrapper: "→ reply · .text()" },
    { kind: "request", label: "First", wrapper: undefined },
  ]);
  const removed = removeTypeScriptStep(text, text, reply).text;
  assert.equal(removed, flow(`  await vu.get("/first", { name: "First" });`));
});

test("the request form edits mergeOptions inputs and keeps the helper and overrides", () => {
  for (const prefix of ['return vu.get(', 'const results = vu.get(', 'return vu.request("GET", ']) {
    const text = flow(`  ${prefix}"/country/is-eu", mergeOptions({
    name: "Country",
    query: { countryCode: vu.vars.countryCode },
    headers: magiJsonHeaders(vu),
    check: { contains: "isEu" }, // preserve
  }, extra));`);
    const node = only(text);
    assert.equal(node.label, "Country");
    assert.ok(node.hasAssertions);
    const model = formModel(text, node)!;
    const plan = structuredClone(model.data) as any;
    assert.deepEqual(plan.request.query, { countryCode: "${vu.vars.countryCode}" });
    assert.deepEqual(plan.request.useHeaders, ["magiJsonHeaders(vu)"]);
    plan.request.name = "Region";
    assert.equal(applyForm(text, text, node, plan), text.replace('"Country"', '"Region"'));
    const ruled = addTypeScriptResponseRule(text, text, node, { kind: "extract", name: "id", value: { jsonPath: "$.id" }, label: "id" } as never);
    assert.match(ruled.text, /extract: .*id/);
    assert.ok(ruled.text.includes("}, extra));"));
  }
});

test("typed inline options expose bodies and opaque helper inputs stay code", () => {
  const text = flow('  return vu.post("/", ({ json: { ...payload } } satisfies Options));');
  assert.equal(formModel(text, only(text))?.computed?.body, "json: { ...payload }");
  const opaque = flow('  return vu.get("/", mergeOptions(base, extra));');
  assert.equal(formModel(opaque, only(opaque)), null);
});
