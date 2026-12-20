import type { RunSetup } from "./run-setup.ts";

function shellQuote(value: string, windows: boolean): string {
  // Single-quote user text so paths, shell metacharacters and line breaks stay in one argument.
  return windows
    ? "'" + value.replace(/['\u2018\u2019\u201a\u201b]/g, c => "'" + c) + "'"
    : "'" + value.replaceAll("'", "'\\''") + "'";
}

export function runCommand(project: string, setup: RunSetup, onError: string, proxy: string, windows: boolean): string {
  const quote = (value: string) => shellQuote(value, windows);
  const args = ["bt run", quote(project), "--test=" + quote(setup.test),
    "--run-name=" + quote(setup.name)];
  if (setup.description) args.push("--description=" + quote(setup.description));
  if (onError !== "plan") args.push("--on-error=" + quote(onError));
  const command = args.join(" ");
  if (!proxy) return command;
  if (!windows) return "BT_STUDIO_PROXY=" + quote(proxy) + " " + command;
  return "& { $previous = $env:BT_STUDIO_PROXY; try { $env:BT_STUDIO_PROXY = " +
    quote(proxy) + "; " + command + " } finally { $env:BT_STUDIO_PROXY = $previous } }";
}

// The bound address contains the selected port, including any fallback.
// Keep a configured DNS name so WSS can check the certificate against it.
export function generatorTarget(address: string, configured: string, hostname?: string) {
  const split = address.lastIndexOf(":");
  const bound = address.slice(0, split);
  const wildcard = bound === "0.0.0.0" || bound === "[::]";
  const host = wildcard ? hostname ?? "" : configured.slice(0, configured.lastIndexOf(":")) || bound;
  return {
    host, wildcard, port: address.slice(split + 1),
    loopback: bound.startsWith("127.") || bound === "[::1]",
  };
}

export function generatorCommand(host: string, port: string, tls: boolean, token: string, windows: boolean): string {
  host = host.trim();
  if (!host || /[\s/?#@\\]/.test(host)) return "";
  if (host.includes(":") && !host.startsWith("[")) host = "[" + host + "]";
  const scheme = tls ? "wss" : "ws";
  try {
    const url = new URL(scheme + "://" + host + ":" + port);
    if (!url.hostname || url.hostname === "0.0.0.0" || url.hostname === "[::]") return "";
    const endpoint = scheme + "://" + url.hostname + ":" + port;
    return "bt load-generator --connect " + shellQuote(endpoint, windows) +
      " --token=" + shellQuote(token, windows);
  } catch {
    return "";
  }
}
