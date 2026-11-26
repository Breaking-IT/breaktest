// Opening a JMX in the Studio: convert it into a project beside it, then open that project.
// Every attempt ends in the opened project or in a failure the Studio shows; never in nothing.

import type { JmxImported } from "./backend";

/** What the Studio shows while a JMX is opened: the conversion running, or why it failed. */
export type JmxImportState = { phase: "converting"; source: string } | { phase: "failed"; source: string; error: string } | null;

/** The message of whatever a command rejected with: a Tauri command rejects with a string. */
export function errorText(error: unknown): string {
  if (error instanceof Error) return error.message || error.name;
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && typeof (error as { message?: unknown }).message === "string") return (error as { message: string }).message;
  try {
    return JSON.stringify(error) ?? String(error);
  } catch {
    return String(error);
  }
}

export type JmxImportSteps = {
  /** Converts the JMX; resolves to the new project. */
  convert(source: string): Promise<JmxImported>;
  /** Opens the converted project; rejects when it did not open. */
  open(path: string): Promise<void>;
  /** Shows the state: converting, failed, or nothing (done). */
  show(state: JmxImportState): void;
};

/** Converts `source` and opens the result. Resolves to what was imported once it is open, or
 * null after showing why it failed. */
export async function importJmxFile(source: string, steps: JmxImportSteps): Promise<JmxImported | null> {
  steps.show({ phase: "converting", source });
  let converted: JmxImported;
  try {
    converted = await steps.convert(source);
  } catch (error) {
    steps.show({ phase: "failed", source, error: errorText(error).trim() || "The file could not be converted." });
    return null;
  }
  try {
    await steps.open(converted.path);
  } catch (error) {
    const reason = errorText(error).trim();
    steps.show({ phase: "failed", source, error: `Converted to ${converted.path}, but the project did not open${reason ? `: ${reason}` : "."}` });
    return null;
  }
  steps.show(null);
  return converted;
}
