import type { RunSetup } from "./run-setup.ts";

export function runCommand(project: string, setup: RunSetup, onError: string, proxy: string, windows: boolean): string {
  // Single-quote user text so paths, shell metacharacters and line breaks stay in one argument.
  const quote = (value: string) => windows
    ? "'" + value.replace(/['\u2018\u2019\u201a\u201b]/g, c => "'" + c) + "'"
    : "'" + value.replaceAll("'", "'\\''") + "'";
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
