import { dashboardRequests } from "./live-chart.ts";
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

/** Keep diagnostics alongside stderr. Failed samples and their reasons belong in results. */
export function eventLogLines(event: EngineEvent): string[] {
  switch (event.type) {
    case "diagnostic": return [`[${event.severity}] ${event.name}: ${event.message}`];
    case "phase": return [`[info] ${event.message}`];
    case "summary": {
      const lines = [`[info] ${dashboardRequests([], event)} requests completed, ${event.errors} failed`];
      if (event.droppedArrivals) lines.push(`[warn] ${event.droppedArrivals} arrivals dropped at the user limit`);
      return lines;
    }
    default: return [];
  }
}
