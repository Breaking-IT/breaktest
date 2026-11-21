import { test } from "node:test";
import assert from "node:assert/strict";
import { addTypeScriptStep, typescriptOutline } from "../src/lib/typescript-plan.ts";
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
  assert.deepEqual(f.fields.map(f => f.key).sort(), ["bindAddress","bindPort","closeSocket","host","match","name","payload","port","response","socketId","timeout","waitForResponse"]);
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

test("receiver supports binary and text matching, timeout failure, and reset", () => {
  let src = flow("udpReceive", "{socketId: 'dns'}");
  assert.deepEqual(form(src).fields.map(f=>f.key).sort(), ["closeSocket","failOnTimeout","match","name","response","socketId","timeout"]);
  for (const [mode, input, expected] of [
    ["hex", "00 fF", "00 ff"], ["text", 'line 1\n"line 2"', 'line 1\n"line 2"'], ["expression", "packet.subarray(0, 2)", "packet.subarray(0, 2)"],
  ] as const) {
    src = form(src).set("match", mode, input);
    assert.equal(form(src).field("match").mode, mode);
    assert.equal(form(src).field("match").input, expected);
  }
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

test("WebSocket Connect takes Match handlers with editable patterns and nested samplers", () => {
  let text = flow("wsConnect", '{ socketId: "socket", url: "ws://localhost" /* keep */ }');
  const connect = () => typescriptOutline(text).outline[0].children[0];
  text = addTypeScriptStep(text, text, connect(), "wsMatch", "inside").text;
  assert.match(text, /\/\* keep \*\//);
  const handler = () => connect().children[0];
  assert.equal(handler().kind, "wsMatch");
  const match = udpFields(text, handler()).find(field => field.key === "match")!;
  assert.equal(match.mode, "exact");
  text = editUdpField(text, handler(), match, "regex", "^order/");
  text = addTypeScriptStep(text, text, handler(), "wsSend", "inside").text;
  assert.equal(handler().children[0].kind, "wsSend");
  text = addTypeScriptStep(text, text, handler(), "code", "inside").text;
  assert.equal(handler().children[1].kind, "code");
  text = addTypeScriptStep(text, text, connect(), "wsMatch", "inside").text;
  assert.equal(connect().children.length, 2);
  assert.equal(udpFields(text, handler()).find(field => field.key === "match")?.input, "^order/");
  assert.deepEqual(typescriptOutline(text).diagnostics, []);
});
