import { isMatchKind, isStreamKind, type MatchKind, type StreamKind } from "./stream-steps.ts";
import ts from "typescript";
import type { OutlineNode } from "./backend.ts";
import { editOptionExpression, fieldTextExpression, literalText, stepCall } from "./typescript-forms.ts";
import { durationSeconds, parseSource, selected, sourceRevision, type TypeScriptNode } from "./typescript-plan.ts";

type Kind = "udpSend" | "udpReceive" | MatchKind | StreamKind;
export type Mode = "text" | "number" | "boolean" | "hex" | "exact" | "regex" | "eventName" | "eventId" | "expression";
type Setting = { key: string; label: string; section: string; type: "string" | "data" | "boolean" | "port" | "integer" | "code"; hint?: string; help?: string; only?: Kind; matchFormats?: "message" | "event" };
const settings: Setting[] = [
  { key: "report", label: "Record request sample", section: "Sampler", type: "string", hint: "Always" },
  { key: "name", label: "Sample name", section: "Sampler", type: "string" },
  { key: "socketId", label: "Socket ID", section: "Sampler", type: "string" },
  { key: "host", label: "Hostname or IP", section: "Endpoint", type: "string", only: "udpSend" },
  { key: "port", label: "Destination port", section: "Endpoint", type: "port", only: "udpSend" },
  { key: "bindAddress", label: "Local bind address", section: "Endpoint", type: "string", only: "udpSend", hint: "Any interface" },
  { key: "bindPort", label: "Local bind port", section: "Endpoint", type: "port", only: "udpSend", hint: "Ephemeral" },
  { key: "payload", label: "Payload", section: "Datagram", type: "data", only: "udpSend" },
  { key: "waitForResponse", label: "Wait for response", section: "Response", type: "boolean", only: "udpSend", hint: "Yes" },
  { key: "receiveBufferSize", label: "Receive buffer (datagrams)", section: "Response", type: "integer", only: "udpSend", hint: "1 (64 with handlers)", help: "Keep 1 to 64 unread datagrams on a named socket. When full, the oldest is dropped. Set this when opening the socket." },
  { key: "response", label: "Response body", section: "Response", type: "string", hint: "Keep" },
  { key: "timeout", label: "Response timeout", section: "Response", type: "string", hint: "60s" },
  { key: "match", label: "Response contains", section: "Response", type: "data", hint: "Any datagram" },
  { key: "failOnTimeout", label: "Fail on timeout", section: "Response", type: "boolean", only: "udpReceive", hint: "No" },
  { key: "closeSocket", label: "Close socket after sample", section: "Socket lifecycle", type: "boolean", hint: "No" },
];

const sseSettings: Setting[] = [
  {key:"name",label:"Sample name",section:"Sampler",type:"string"},
  {key:"socketId",label:"Stream ID",section:"Sampler",type:"string"},
  {key:"url",label:"Stream URL",section:"Connection",type:"string",only:"sseConnect"},
  {key:"method",label:"HTTP method",section:"Connection",type:"string",only:"sseConnect",hint:"GET"},
  {key:"body",label:"Request body",section:"Connection",type:"data",only:"sseConnect"},
  {key:"headers",label:"Request headers",section:"Connection",type:"code",only:"sseConnect"},
  {key:"existingSessionAction",label:"Existing stream",section:"Connection",type:"string",only:"sseConnect",hint:"Reconnect"},
  {key:"id",label:"Recording ID",section:"Connection",type:"string",only:"sseConnect"},
  {key:"listeners",label:"Named event listeners",section:"Incoming events",type:"code",only:"sseConnect",
    hint:'{ updates: { eventName: "update" } }',help:"Each listener queues matching events for an SSE Receive step with that listener name."},
  {key:"maxEventBytes",label:"Maximum event bytes",section:"Incoming events",type:"integer",only:"sseConnect",hint:"1048576"},
  {key:"countIncoming",label:"Record incoming event samples",section:"Incoming events",type:"boolean",only:"sseConnect",hint:"Yes"},
  {key:"incomingSampleName",label:"Fixed incoming sample name",section:"Incoming events",type:"string",only:"sseConnect"},
  {key:"match",label:"Event matcher",section:"Events",type:"string",only:"sseReceive"},
  {key:"listener",label:"Listener name",section:"Events",type:"string",only:"sseReceive"},
  {key:"failOnTimeout",label:"Fail on timeout",section:"Events",type:"boolean",only:"sseReceive",hint:"Yes"},
  {key:"timeout",label:"Operation timeout",section:"Timing",type:"string",hint:"10s"},
];

const wsSettings: Setting[] = [
  { key:"name", label:"Sample name", section:"Sampler", type:"string" },
  { key:"socketId", label:"Socket ID", section:"Sampler", type:"string" },
  { key:"url", label:"WebSocket URL", section:"Connection", type:"string", only:"wsConnect" },
  { key:"existingSessionAction", label:"Existing socket", section:"Connection", type:"string", only:"wsConnect", hint:"Reconnect" },
  { key:"compression", label:"Per-message deflate", section:"Connection", type:"boolean", only:"wsConnect", hint:"No" },
  { key:"headers", label:"Handshake headers", section:"Connection", type:"code", only:"wsConnect" },
  { key:"id", label:"Recording ID", section:"Connection", type:"string", only:"wsConnect" },
  { key:"payload", label:"Payload", section:"Message", type:"data", only:"wsSend" },
  { key:"waitForResponse", label:"Wait for reply", section:"Response", type:"boolean", only:"wsSend", hint:"No (unless matching)" },
  { key:"countIncoming", label:"Record incoming messages as samples", section:"Incoming messages", type:"boolean", only:"wsConnect", hint:"Yes" },
  { key:"incomingSampleName", label:"Incoming sample name", section:"Incoming messages", type:"string", only:"wsConnect", hint:"Connect name / message" },
  ...(["wsSend","wsReceive"] as const).map(only => ({ key:"match", label:"Message matcher", section:"Response", type:"data" as const, only })),
  { key:"timeout", label:"Operation timeout", section:"Timing", type:"string", hint:"10s" },
];

export type UdpField = Setting & { mode: Mode; input: string; code?: string; inherited: boolean; required: boolean };

const matchSettings: Setting[] = [
  { key: "name", label: "Name", section: "Match", type: "string" },
  { key: "match", label: "Message", section: "Match", type: "data", matchFormats: "message" },
];

const eventMatchSettings: Setting[] = [
  matchSettings[0],
  { key: "match", label: "Event", section: "Match", type: "data", matchFormats: "event" },
];

function optionsOf(text: string, node: OutlineNode) {
  if (isMatchKind(node.kind)) {
    const { root, syntax } = selected(text, node);
    if (!ts.isObjectLiteralExpression(syntax)) throw new Error("Select a match handler.");
    return { root, arg: syntax, call: undefined };
  }
  const root = parseSource(text, "flow.ts");
  const step = stepCall(root, node);
  if (!step || step.method !== node.kind || !(isStreamKind(step.method) || ["udpSend", "udpReceive"].includes(step.method))) throw new Error("Select a socket sampler.");
  return { root, arg: step.call.arguments[0], call: step.call };
}

// Read the final explicit assignment, unless a later spread or computed key can override it.
function member(arg: ts.Expression | undefined, key: string) {
  if (!arg || !ts.isObjectLiteralExpression(arg)) return { inherited: !!arg };
  for (let i = arg.properties.length - 1; i >= 0; i--) {
    const p = arg.properties[i];
    if (ts.isSpreadAssignment(p) || ts.isComputedPropertyName(p.name)) return { inherited: true };
    if (p.name && (ts.isIdentifier(p.name) || ts.isStringLiteral(p.name)) && p.name.text === key) {
      if (ts.isPropertyAssignment(p)) return { inherited: false, prop: p, value: p.initializer };
      if (ts.isShorthandPropertyAssignment(p)) return { inherited: false, prop: p, value: p.name };
      return { inherited: true };
    }
  }
  return { inherited: false };
}

function literalBytes(v: ts.Expression): string | undefined {
  if (!ts.isNewExpression(v) || !ts.isIdentifier(v.expression) || v.expression.text !== "Uint8Array" || v.arguments?.length !== 1) return;
  const array = v.arguments[0];
  if (!ts.isArrayLiteralExpression(array)) return;
  const bytes: string[] = [];
  for (const item of array.elements) {
    if (!ts.isNumericLiteral(item)) return;
    const n = Number(item.text);
    if (!Number.isInteger(n) || n < 0 || n > 255) return;
    bytes.push(n.toString(16).padStart(2, "0"));
  }
  return bytes.join(" ");
}

function settingsFor(kind: string): Setting[] {
  if (kind === "sseMatch") return eventMatchSettings;
  if (isMatchKind(kind)) return matchSettings;
  if (kind.startsWith("sse")) return sseSettings;
  return isStreamKind(kind) ? wsSettings : settings;
}

function patternMode(key: string, format: Setting["matchFormats"]): Mode | undefined {
  if (key === "exact" || key === "regex") return key;
  if (format === "event" && (key === "eventName" || key === "eventId")) return key;
}

export function udpFields(text: string, node: OutlineNode): UdpField[] {
  const { root, arg } = optionsOf(text, node);
  const needsSocketId = node.kind === "udpReceive" || isStreamKind(node.kind)
    || (node.kind === "udpSend" && (!!member(arg, "on").prop || !!member(arg, "receiveBufferSize").prop));
  return settingsFor(node.kind).filter(s => !s.only || s.only === node.kind).map(s => {
    const { inherited, value } = member(arg, s.key);
    let mode: Mode = s.type==="code" ? "expression" : s.type === "boolean" ? "boolean" : (s.type === "port" || s.type === "integer") ? "number" : "text";
    const code = value?.getText(root);
    let input = "";
    if (value && code !== "undefined") {
      const hex = s.type === "data" ? literalBytes(value) : undefined;
      const pattern = s.matchFormats && ts.isObjectLiteralExpression(value) && value.properties.length === 1
        ? value.properties[0] : undefined;
      const format = pattern && ts.isPropertyAssignment(pattern) && ts.isIdentifier(pattern.name)
        ? patternMode(pattern.name.text, s.matchFormats) : undefined;
      if (hex !== undefined) { mode = "hex"; input = hex; }
      else if (format && pattern && ts.isPropertyAssignment(pattern) && ts.isStringLiteralLike(pattern.initializer)) {
        mode = format;
        input = literalText(pattern.initializer.text);
      }
      else if (mode === "text" && ts.isStringLiteralLike(value)) input = literalText(value.text);
      else if (mode === "number" && ts.isNumericLiteral(value)) input = String(Number(value.text));
      else if (mode === "boolean" && (code === "true" || code === "false")) input = code;
      else { mode = "expression"; input = code!; }
    }
    const required = (isMatchKind(node.kind) && s.key === "match")
      || (s.key === "payload" && ["wsSend","udpSend"].includes(node.kind))
      || s.key === "url" || (s.key === "socketId" && needsSocketId);
    return { ...s, input, mode, inherited, code, required };
  });
}

// The browser URL parser validates bracketed IPv6, including embedded IPv4.
function isBindAddress(ip: string): boolean {
  if (ip.includes(":")) {
    if (!/^[0-9a-f:.]+$/i.test(ip)) return false;
    try { return new URL(`http://[${ip}]/`).hostname.length > 0; }
    catch { return false; }
  }
  const octets = ip.split(".");
  return octets.length === 4 && octets.every(o => /^(0|[1-9]\d{0,2})$/.test(o) && Number(o) <= 255);
}

function serialize(field: UdpField, mode: Mode, input: string): string | undefined {
  if (!input && field.type !== "data" && !field.required) return undefined;
  // The same `${…}` entry works in literal fields and on its own in an expression field.
  if ((mode === "text" || mode === "number" || (mode === "expression" && input.startsWith("${"))) && input.includes("${")) {
    const code = fieldTextExpression(input);
    if (field.key === "report") return `(${code}) as "always" | "onError" | "never"`;
    if (field.key === "response") return `(${code}) as "keep" | "discard"`;
    if (field.type === "port" || field.type === "integer") return `Number(${code})`;
    if (field.type === "boolean") return `(${code} === "true")`;
    if (field.key === "timeout" && !code.startsWith('"')) return `${code} as import("breaktest").Duration`;
    return code;
  }
  if (mode === "exact" || mode === "regex" || mode === "eventName" || mode === "eventId") return `{ ${mode}: ${fieldTextExpression(input)} }`;
  if (mode === "expression") {
    const expr = input.trim();
    const source = `({ value: ${expr}\n})`;
    const parsed = parseSource(source, "expression.ts") as ts.SourceFile & { parseDiagnostics: ts.Diagnostic[] };
    const statement = parsed.statements[0];
    const object = statement && ts.isExpressionStatement(statement) && ts.isParenthesizedExpression(statement.expression) && statement.expression.expression;
    if (parsed.parseDiagnostics.length || parsed.statements.length !== 1 || !object || !ts.isObjectLiteralExpression(object)
        || object.properties.length !== 1 || !ts.isPropertyAssignment(object.properties[0])
        || object.properties[0].initializer.getText(parsed) !== expr) throw new Error("Enter one TypeScript expression.");
    return expr;
  }
  if (mode === "hex") {
    const hex = input.replace(/\s/g, "");
    if (!/^(?:[\da-f]{2})*$/i.test(hex)) throw new Error("Enter hexadecimal byte pairs, such as 00 ff.");
    return `new Uint8Array([${(hex.match(/../g) ?? []).map(b => "0x" + b.toLowerCase()).join(", ")}])`;
  }
  if (mode === "number") {
    if (field.type === "integer") {
      if (!/^\d+$/.test(input) || !Number.isSafeInteger(Number(input)) || Number(input)<1) throw new Error("Enter a positive whole number.");
      if (field.key === "receiveBufferSize" && Number(input) > 64) throw new Error("Enter a receive buffer size from 1 to 64.");
      return String(Number(input));
    }
    const min = field.key === "port" ? 1 : 0;
    if (!/^\d+$/.test(input) || Number(input) < min || Number(input) > 65535) throw new Error(`Enter a port from ${min} to 65535.`);
    return String(Number(input));
  }
  if (mode === "boolean") {
    if (input !== "true" && input !== "false") throw new Error("Choose Yes or No.");
    return input;
  }
  if (field.key === "timeout" && durationSeconds(input) === null) throw new Error("Enter a duration such as 500ms or 60s.");
  if (field.key === "response" && input !== "keep" && input !== "discard") throw new Error("Choose Keep or Discard.");
  if (field.key === "existingSessionAction" && !["reconnect", "reuse", "fail"].includes(input)) throw new Error("Choose Reconnect, Reuse or Fail.");
  if (field.key === "socketId" && !input.trim()) throw new Error("Enter a socket ID.");
  if (field.key === "bindAddress") {
    const ip = input.trim();
    if (!isBindAddress(ip)) throw new Error("Enter a local IPv4 or IPv6 address, such as 192.0.2.10 or ::1.");
    return JSON.stringify(ip);
  }
  return JSON.stringify(input);
}

export function editUdpField(text: string, node: OutlineNode, field: UdpField, mode: Mode, input: string | undefined): string {
  if ((node as TypeScriptNode).source.revision !== sourceRevision(text)) throw new Error("Wait for the outline to update.");
  if (input === undefined && field.required) throw new Error(`${field.label} is required.`);
  const code = input === undefined ? undefined : serialize(field, mode, input);
  const { root, arg, call } = optionsOf(text, node);
  const { inherited, prop } = member(arg, field.key);
  if (code === undefined && !prop) return text;
  if (code === field.code) return text;
  const assignment = `${field.key}: ${code}`;
  if (!arg && call) return text.slice(0, call.arguments.pos) + `{ ${assignment} }` + text.slice(call.arguments.pos);
  if (!arg) throw new Error("Select an options object.");
  if (!ts.isObjectLiteralExpression(arg) || inherited) {
    if (!call) throw new Error("Edit computed match handler options in TypeScript.");
    return text.slice(0, arg.getStart(root)) + `{ ...(${arg.getText(root)}), ${assignment} }` + text.slice(arg.end);
  }
  if (prop && ts.isShorthandPropertyAssignment(prop) && code !== undefined) {
    return text.slice(0, prop.getStart(root)) + assignment + text.slice(prop.end);
  }
  return editOptionExpression(root, arg, field.key, code);
}

/** Read a simple header object without evaluating expressions. Complex objects stay editable as code. */
export function socketHeaders(text: string, node: OutlineNode): Record<string, string> | null {
  const { root, arg } = optionsOf(text, node);
  const found = member(arg, "headers");
  if (found.inherited) return null;
  if (!found.value) return {};
  if (!ts.isObjectLiteralExpression(found.value)) return null;
  // Keep comments attached to their original source rather than rewriting them as table rows.
  const scanner = ts.createScanner(ts.ScriptTarget.Latest, false, ts.LanguageVariant.Standard, found.value.getText(root));
  for (let token = scanner.scan(); token !== ts.SyntaxKind.EndOfFileToken; token = scanner.scan()) {
    if (token === ts.SyntaxKind.SingleLineCommentTrivia || token === ts.SyntaxKind.MultiLineCommentTrivia) return null;
  }
  const rows: [string, string][] = [];
  for (const property of found.value.properties) {
    if (!ts.isPropertyAssignment(property) || ts.isComputedPropertyName(property.name)) return null;
    const name = ts.isIdentifier(property.name) || ts.isStringLiteralLike(property.name) || ts.isNumericLiteral(property.name) ? property.name.text : null;
    if (name === null || rows.some(([existing]) => existing.toLowerCase() === name.toLowerCase())) return null;
    const value = property.initializer;
    rows.push([name, ts.isStringLiteralLike(value) ? literalText(value.text) : '${' + value.getText(root) + '}']);
  }
  return Object.fromEntries(rows);
}

/** Write changed rows while retaining the original code for unchanged header values. */
export function editSocketHeaders(text: string, node: OutlineNode, headers: Record<string, string>): string {
  const before = socketHeaders(text, node);
  if (!before) throw new Error("Edit these computed headers as TypeScript.");
  const { root, arg } = optionsOf(text, node);
  const found = member(arg, "headers");
  const properties = found.value && ts.isObjectLiteralExpression(found.value) ? found.value.properties : [];
  const original = new Map<string, string>();
  for (const property of properties) {
    if (!ts.isPropertyAssignment(property)) continue;
    const name = ts.isIdentifier(property.name) || ts.isStringLiteralLike(property.name) || ts.isNumericLiteral(property.name) ? property.name.text : "";
    original.set(name, property.initializer.getText(root));
  }
  const entries = Object.entries(headers).map(([name, value]) => {
    const previousName = before[name] === value ? name : Object.keys(before).find(key => !(key in headers) && before[key] === value);
    const code = previousName && original.get(previousName) || fieldTextExpression(value);
    return `${JSON.stringify(name)}: ${code}`;
  });
  const field = udpFields(text, node).find(item => item.key === "headers");
  if (!field) throw new Error("This sampler does not accept headers.");
  return editUdpField(text, node, field, "expression", `{ ${entries.join(", ")} }`);
}
