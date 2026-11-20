import ts from "typescript";
import type { OutlineNode } from "./backend.ts";
import { editOptionExpression, fieldTextExpression, literalText, stepCall } from "./typescript-forms.ts";
import { durationSeconds, parseSource, sourceRevision, type TypeScriptNode } from "./typescript-plan.ts";

type Kind = "udpSend" | "udpReceive";
export type Mode = "text" | "number" | "boolean" | "hex" | "expression";
type Setting = { key: string; label: string; section: string; type: "string" | "data" | "boolean" | "port"; hint?: string; only?: Kind };
const settings: Setting[] = [
  { key: "name", label: "Sample name", section: "Sampler", type: "string" },
  { key: "socketId", label: "Socket ID", section: "Sampler", type: "string" },
  { key: "host", label: "Hostname or IP", section: "Endpoint", type: "string", only: "udpSend" },
  { key: "port", label: "Destination port", section: "Endpoint", type: "port", only: "udpSend" },
  { key: "bindAddress", label: "Local bind address", section: "Endpoint", type: "string", only: "udpSend", hint: "Any interface" },
  { key: "bindPort", label: "Local bind port", section: "Endpoint", type: "port", only: "udpSend", hint: "Ephemeral" },
  { key: "payload", label: "Payload", section: "Datagram", type: "data", only: "udpSend" },
  { key: "waitForResponse", label: "Wait for response", section: "Response", type: "boolean", only: "udpSend", hint: "Yes" },
  { key: "response", label: "Response body", section: "Response", type: "string", hint: "Keep" },
  { key: "timeout", label: "Response timeout", section: "Response", type: "string", hint: "60s" },
  { key: "match", label: "Response contains", section: "Response", type: "data", hint: "Any datagram" },
  { key: "failOnTimeout", label: "Fail on timeout", section: "Response", type: "boolean", only: "udpReceive", hint: "No" },
  { key: "closeSocket", label: "Close socket after sample", section: "Socket lifecycle", type: "boolean", hint: "No" },
];

export type UdpField = Setting & { mode: Mode; input: string; code?: string; inherited: boolean; required: boolean };

function optionsOf(text: string, node: OutlineNode) {
  const root = parseSource(text, "flow.ts");
  const step = stepCall(root, node);
  if (!step || step.method !== node.kind || !["udpSend", "udpReceive"].includes(step.method)) throw new Error("Select a UDP sampler.");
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

export function udpFields(text: string, node: OutlineNode): UdpField[] {
  const { root, arg } = optionsOf(text, node);
  return settings.filter(s => !s.only || s.only === node.kind).map(s => {
    const { inherited, value } = member(arg, s.key);
    let mode: Mode = s.type === "boolean" ? "boolean" : s.type === "port" ? "number" : "text";
    const code = value?.getText(root);
    let input = "";
    if (value && code !== "undefined") {
      const hex = s.type === "data" ? literalBytes(value) : undefined;
      if (hex !== undefined) { mode = "hex"; input = hex; }
      else if (mode === "text" && ts.isStringLiteralLike(value)) input = literalText(value.text);
      else if (mode === "number" && ts.isNumericLiteral(value)) input = String(Number(value.text));
      else if (mode === "boolean" && (code === "true" || code === "false")) input = code;
      else { mode = "expression"; input = code!; }
    }
    return { ...s, input, mode, inherited, code, required: s.key === "payload" || (node.kind === "udpReceive" && s.key === "socketId") };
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
    if (field.key === "response") return `(${code}) as "keep" | "discard"`;
    if (field.type === "port") return `Number(${code})`;
    if (field.type === "boolean") return `(${code} === "true")`;
    if (field.key === "timeout" && !code.startsWith('"')) return `${code} as import("breaktest").Duration`;
    return code;
  }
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
  if (!arg) return text.slice(0, call.arguments.pos) + `{ ${assignment} }` + text.slice(call.arguments.pos);
  if (!ts.isObjectLiteralExpression(arg) || inherited) {
    return text.slice(0, arg.getStart(root)) + `{ ...(${arg.getText(root)}), ${assignment} }` + text.slice(arg.end);
  }
  if (prop && ts.isShorthandPropertyAssignment(prop) && code !== undefined) {
    return text.slice(0, prop.getStart(root)) + assignment + text.slice(prop.end);
  }
  return editOptionExpression(root, arg, field.key, code);
}
