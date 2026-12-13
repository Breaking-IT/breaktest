import { test } from "node:test";
import assert from "node:assert/strict";
import { addTypeScriptStep, duplicateTypeScriptStep, moveTypeScriptStep, typescriptOutline } from "../src/lib/typescript-plan.ts";
import { editUdpField, udpFields, socketHeaders, editSocketHeaders, type Mode } from "../src/lib/udp-form.ts";

const flow = (method: string, options: string) => `export default flow({}, async vu => {
  const result = await vu.${method}(${options});
});`;
function form(text: string) {
  const outline = typescriptOutline(text);
  assert.deepEqual(outline.diagnostics, []);
  const node = outline.outline[0].children[0];
  const fields = udpFields(text, node);
  const field = (key: string) => fields.find(f => f.key === key)!;
  return { fields, field, set: (key: string, mode: Mode, input?: string) => editUdpField(text, node, field(key), mode, input) };
}

test("the DNS sampler exposes all send settings and preserves computed fields when editing", () => {
  const src = flow("udpSend", `{
    host: vu.vars.dnsServer, // profile resolver
    port: Number(vu.vars.dnsPort || 53),
    payload: buildAQuery(domain, id),
  }`);
  const f = form(src);
  assert.deepEqual(f.fields.map(f => f.key).sort(), ["bindAddress","bindPort","closeSocket","host","match","name","payload","port","receiveBufferSize","report","response","socketId","timeout","waitForResponse"]);
  for (const key of ["host", "port", "payload"]) assert.equal(f.field(key).mode, "expression");
  const edited = f.set("port", "number", "5353");
  assert.equal(edited, src.replace("Number(vu.vars.dnsPort || 53)", "5353"));
  assert.equal(form(edited).field("port").mode, "number");
  const timed = form(edited).set("timeout", "text", "250ms");
  assert.equal(form(timed).field("timeout").input, "250ms");
  assert.equal(form(form(timed).set("timeout", "text")).field("timeout").code, undefined);
  assert.throws(() => f.set("port", "number", "65536"), /port/);
  assert.throws(() => f.set("timeout", "text", "later"), /duration/);
  for (const bad of ["localhost", "999.999.999.999", "01.2.3.4", ":::::", "1::2::3", "::ffff:300.1.2.3"])
    assert.throws(() => f.set("bindAddress", "text", bad), /IPv4 or IPv6/);
  for (const ip of ["192.0.2.10", "::1", "fe80::1", "::ffff:192.0.2.10"])
    assert.equal(form(f.set("bindAddress", "text", " " + ip + " ")).field("bindAddress").input, ip);
});

test("receive buffer size is a bounded datagram count on named sends", () => {
  const field = "receiveBufferSize";
  const f = form(flow("udpSend", `{ socketId: "feed", payload: "subscribe" }`));
  for (const bad of ["0", "1.5", "65"]) assert.throws(() => f.set(field, "number", bad));
  const edited = form(f.set(field, "number", "64"));
  assert.equal(edited.field(field).code, "64");
  assert.equal(edited.field("socketId").required, true);
  assert.equal(form(edited.set(field, "number")).field(field).code, undefined);
});

test("receiver supports binary and text matching, timeout failure, and reset", () => {
  let src = flow("udpReceive", "{socketId: 'dns'}");
  assert.deepEqual(form(src).fields.map(f=>f.key).sort(), ["closeSocket","failOnTimeout","match","name","report","response","socketId","timeout"]);
  for (const [mode, input, expected] of [
    ["hex", "00 fF", "00 ff"], ["text", 'line 1\n"line 2"', 'line 1\n"line 2"'], ["expression", "packet.subarray(0, 2)", "packet.subarray(0, 2)"],
  ] as const) {
    src = form(src).set("match", mode, input);
    assert.equal(form(src).field("match").mode, mode);
    assert.equal(form(src).field("match").input, expected);
  }
  src = form(src).set("report", "text", "never");
  assert.equal(form(src).field("report").input, "never");
  src = form(src).set("response", "text", "discard");
  assert.equal(form(src).field("response").input, "discard");
  src = form(src).set("failOnTimeout", "boolean", "true");
  assert.equal(form(src).field("failOnTimeout").input, "true");
  src = form(src).set("match", "text");
  assert.equal(form(src).field("match").code, undefined);
  assert.throws(() => form(src).set("match","hex","f"), /byte pairs/);
  assert.throws(() => form(src).set("match","expression","x, extra: 1"), /one TypeScript expression/);
  assert.throws(() => form(src).set("socketId","text",""), /socket ID/);
});

test("empty datagrams, shorthand properties and inherited options stay editable", () => {
  const f = form(flow("udpSend", "{ payload, socketId, ...endpoint }"));
  assert.equal(f.field("host").inherited, true);
  const src = f.set("payload", "hex", "");
  assert.match(src, /\.\.\.endpoint/);
  assert.equal(form(src).field("payload").code, "new Uint8Array([])");
  assert.equal(form(flow("udpSend", "{payload}")).set("payload", "text", ""), flow("udpSend", '{payload: ""}'));
  assert.equal(form(flow("udpSend", "{socketId, payload}")).set("socketId", "text"), flow("udpSend", "{ payload}"));
  const fromOptions = form(flow("udpSend", "options")).set("name", "text", "DNS query");
  assert.match(fromOptions, /\.\.\.\(options\), name: "DNS query"/);
});

test("variable completions generate typed endpoint settings and preserve literal payload text", () => {
  const f = form(flow("udpSend", '{ host: "localhost", port: 53, payload: "query" }'));
  assert.equal(form(f.set("host", "text", '${vu.vars.dnsServer}')).field("host").code, "vu.vars.dnsServer");
  assert.equal(form(f.set("port", "number", '${vu.vars.dnsPort}')).field("port").code, "Number(vu.vars.dnsPort)");
  assert.equal(form(f.set("name", "text", 'lookup ${vu.vars.domain}')).field("name").code, '`lookup ${vu.vars.domain}`');
  assert.equal(form(f.set("timeout", "text", '${vu.vars.timeout}')).field("timeout").code, 'vu.vars.timeout as import("breaktest").Duration');
  assert.equal(form(f.set("payload", "text", '$${raw}')).field("payload").input, '$${raw}');
  assert.throws(() => f.set("name", "text", 'lookup ${'), /closing/);
  const r = form(flow("udpReceive", '{socketId:"dns"}'));
  assert.equal(form(r.set("match", "text", '${vu.vars.marker}')).field("match").code, "vu.vars.marker");
});

test("WebSocket steps expose their own options and preserve typed matches", () => {
  let src = flow("wsConnect", '{socketId:"orders", url:"wss://orders.example"}');
  assert.deepEqual(form(src).fields.map(f => f.key).sort(), ["compression","countIncoming","existingSessionAction","headers","id","incomingSampleName","name","socketId","timeout","url"]);
  src = form(src).set("compression", "boolean", "true");
  assert.equal(form(src).field("compression").input, "true");
  assert.throws(() => form(src).set("existingSessionAction", "text", "Reuse"), /Reconnect, Reuse or Fail/);
  assert.equal(form(form(src).set("existingSessionAction", "text", "reuse")).field("existingSessionAction").input, "reuse");
  src = flow("wsSend", '{socketId:"orders", payload:encode(order)}');
  assert.deepEqual(form(src).fields.map(f => f.key).sort(), ["match","name","payload","socketId","timeout","waitForResponse"]);
  src = form(src).set("match", "expression", "{ exact: order.id }");
  assert.equal(form(src).field("payload").input, "encode(order)");
  assert.equal(form(src).field("match").input, "{ exact: order.id }");
  for (const method of ["wsClose","wsReceive"]) {
    const fields = form(flow(method, '{socketId:"orders"}')).fields;
    assert.equal(fields.some(f => f.key === "match"), method === "wsReceive");
    assert.equal(fields.some(f => f.key === "listener"), false);
    assert.equal(fields.some(f => f.key === "payload"), false);
  }
});

test("SSE stream settings and typed matchers round-trip through the outline", () => {
  let src = flow("sseConnect", '{socketId:"feed",url:"https://example.test/events",listeners:{audit:{eventName:"receipt"}}}');
  const fields = form(src).fields.map(f=>f.key);
  for (const key of ["method","body","listeners","countIncoming","incomingSampleName","maxEventBytes","existingSessionAction","id"])
    assert.ok(fields.includes(key));
  src = form(src).set("maxEventBytes","number","1048576");
  assert.equal(form(src).field("maxEventBytes").input,"1048576");
  assert.throws(()=>form(src).set("maxEventBytes","number","0"));
  src = form(flow("sseReceive",'{socketId:"feed"}')).set("match","expression",'{eventName:"receipt",eventId:id}');
  assert.equal(form(src).field("match").input,'{eventName:"receipt",eventId:id}');
  assert.equal(form(src).field("failOnTimeout").hint,"Yes");
});

test("WebSocket headers preserve computed values while editing, renaming, and reordering", () => {
  let text = flow("wsConnect", `{socketId:"s", url:"wss://example.test", headers: {
    "Authorization": token,
    "X-Trace": \`id-\${vu.vars.id}\`,
    "Accept": "application/json"
  }}`);
  const node = () => typescriptOutline(text).outline[0].children[0];
  assert.deepEqual(socketHeaders(text, node()), {
    Authorization: "${token}", "X-Trace": "${`id-${vu.vars.id}`}", Accept: "application/json",
  });
  text = editSocketHeaders(text, node(), { "Accept": "application/json", "Authorization": "${token}", "X-Trace": "${`id-${vu.vars.id}`}", "X-Added": "${vu.vars.extra}" });
  assert.match(text, /"Authorization": token/);
  assert.match(text, /"X-Trace": `id-\$\{vu.vars.id\}`/);
  assert.match(text, /"X-Added": vu.vars.extra/);
  assert.equal(Object.keys(socketHeaders(text, node())!).join(","), "Accept,Authorization,X-Trace,X-Added");
  text = editSocketHeaders(text, node(), { "Renamed": "${token}", "Accept": "application/json" });
  assert.match(text, /"Renamed": token/);
  assert.doesNotMatch(text, /"X-Trace"/);
  for (const expression of ["{...defaults}", "defaults", "{[name]: value}", "{/* keep */ Accept: 'yes'}"]) {
    const complex = flow("wsConnect", `{socketId:"s",url:"wss://example.test",headers:${expression}}`);
    const selected = typescriptOutline(complex).outline[0].children[0];
    assert.equal(socketHeaders(complex, selected), null);
  }
});

for (const [method, kind, options, mode, pattern] of [
  ["wsConnect", "wsMatch", 'socketId: "socket", url: "ws://localhost"', "regex", "^order/"],
  ["udpSend", "udpMatch", 'socketId: "socket", host: "localhost", port: 9000, payload: "ping"', "hex", "ff 00"],
  ["sseConnect", "sseMatch", 'socketId: "socket", url: "http://localhost/events"', "eventId", "receipt"],
] as const) {
  test(`${method} takes ${kind} handlers with editable patterns and nested samplers`, () => {
    let text = flow(method, `{ ${options} /* keep */ }`);
    const connect = () => typescriptOutline(text).outline[0].children[0];
    text = addTypeScriptStep(text, text, connect(), kind, "inside").text;
    assert.ok(text.includes("/* keep */"));
    const handler = () => connect().children[0];
    assert.equal(handler().kind, kind);
    const matchField = () => udpFields(text, handler()).find(field => field.key === "match")!;
    assert.equal(matchField().mode, kind === "sseMatch" ? "eventName" : "exact");
    text = editUdpField(text, handler(), matchField(), mode, pattern);
    text = addTypeScriptStep(text, text, handler(), "wsSend", "inside").text;
    assert.equal(handler().children[0].kind, "wsSend");
    text = addTypeScriptStep(text, text, handler(), "code", "inside").text;
    assert.equal(handler().children[1].kind, "code");
    text = addTypeScriptStep(text, text, connect(), kind, "inside").text;
    assert.equal(connect().children.length, 2);
    assert.equal(matchField().input, pattern);
    assert.equal(matchField().mode, mode);
    text = duplicateTypeScriptStep(text, text, handler()).text;
    const duplicate = connect().children[1];
    assert.equal(duplicate.kind, kind);
    assert.deepEqual(duplicate.children.map(step => step.kind), ["wsSend", "code"]);
    assert.equal(udpFields(text, duplicate).find(field => field.key === "match")?.input, pattern);
    assert.deepEqual(typescriptOutline(text).diagnostics, []);
  });
}

test("a UDP Match needs a named socket", () => {
  const anonymous = flow("udpSend", '{ host: "localhost", port: 9000, payload: "ping" }');
  const target = typescriptOutline(anonymous).outline[0].children[0];
  assert.throws(() => addTypeScriptStep(anonymous, anonymous, target, "udpMatch", "inside"), /socket ID/);
});

test("SSE Match preserves a compound event filter when editing a handler", () => {
  const filter = '{eventName: "update", regex: "^order/"}';
  const src = flow("sseConnect", `{socketId: "feed", url: addr, on: [{match: ${filter}, handle: receive}]}`);
  const handler = typescriptOutline(src).outline[0].children[0].children[0];
  const fields = udpFields(src, handler);
  assert.equal(fields.find(field => field.key === "match")?.mode, "expression");
  const text = editUdpField(src, handler, fields.find(field => field.key === "name")!, "text", "Orders");
  assert.ok(text.includes(filter));
  assert.ok(text.includes("handle: receive"));
});

test("UDP and SSE handlers can be reordered within their own protocol", () => {
  const handlers = `on: [
    { name: "First", match: "one", handle: async () => {} },
    { name: "Second", match: "two", handle: async () => {} },
  ]`;
  const src = `export default flow({}, async vu => {
    await vu.udpSend({ socketId: "udp", payload: "ping", ${handlers} });
    await vu.sseConnect({ socketId: "sse", url: endpoint, ${handlers} });
  });`;
  const [udp, sse] = typescriptOutline(src).outline[0].children;
  for (const [index, sampler] of [udp, sse].entries()) {
    const [first, second] = sampler.children;
    const moved = moveTypeScriptStep(src, src, second, first, "before");
    const result = typescriptOutline(moved.text);
    assert.deepEqual(result.diagnostics, []);
    assert.deepEqual(result.outline[0].children[index].children.map(handler => handler.label), ["Second", "First"]);
  }
  assert.throws(() => moveTypeScriptStep(src, src, udp.children[0], sse.children[0], "before"), /same protocol/);
});
