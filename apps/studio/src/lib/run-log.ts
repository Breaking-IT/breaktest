import type { EngineEvent } from "./backend.ts";

export const logLevels = ["Info", "Warning", "Error"] as const;
export type LogLevel = typeof logLevels[number];

/** Local wall-clock time, captured once when Studio receives the entry. */
export function timestampLog(line: string, time = new Date()): string {
  const clock = [time.getHours(), time.getMinutes(), time.getSeconds()]
    .map(part => String(part).padStart(2, "0")).join(":");
  return clock + "." + String(time.getMilliseconds()).padStart(3, "0") + " " + line;
}

export function logLevel(line: string): LogLevel {
  line = line.replace(/^\d{2}:\d{2}:\d{2}\.\d{3} /, "");
  if (/^(?:.*:\d+:\d+: )?\s*(?:\[(?:warn|warning)\]|(?:warn|warning):)/i.test(line)) return "Warning";
  if (/^(?:.*:\d+:\d+: )?\s*(?:\[error\]|error:)/i.test(line)) return "Error";
  return "Info";
}

/** Keep the severity supplied by structured events when displaying them alongside stderr. */
export function eventLogLines(event: EngineEvent): string[] {
  switch (event.type) {
    case "diagnostic": return [`[${event.severity}] ${event.name}: ${event.message}`];
    case "phase": return [`[info] ${event.message}`];
    case "sample": return event.ok || event.kind !== "request" ? [] : [`[error] ${event.name}: ${event.error || `HTTP ${event.status}`}`];
    case "summary": {
      const lines = [`[info] ${event.requests} requests completed, ${event.errors} failed`];
      if (event.droppedArrivals) lines.push(`[warn] ${event.droppedArrivals} arrivals dropped at the user limit`);
      for (const row of event.rows) {
        if (row.kind !== "request") continue;
        for (const [reason, count] of Object.entries(row.reasons ?? {})) lines.push(`[error] ${row.name}: ${reason} (×${count})`);
      }
      if (event.csv?.error) lines.push(`[error] CSV output: ${event.csv.error}`);
      return lines;
    }
    default: return [];
  }
}
