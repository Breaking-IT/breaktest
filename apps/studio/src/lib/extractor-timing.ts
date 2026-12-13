import type { Diagnostic, OutlineNode } from "./backend.ts";
import { engineRegex, type EngineRegex } from "./engine-regex.ts";
import { previewExtractor, type ExtractPreview, type Extractor, type PreviewResponse } from "./rule-preview.ts";

export type ExtractionTime = { us: number };
export const slowExtraction = (time: ExtractionTime) => time.us > 1000;
function formatUs(us: number) {
  if (us === 0) return "<1";
  if (us < 0.01) return "<0.01";
  if (us > 1000 && us < 1000.01) return ">1000";
  return String(Number(us.toFixed(2)));
}
export const extractionLabel = (time: ExtractionTime) => `Preview · ${formatUs(time.us)} µs`;
export const extractionHint = "Try a narrower match or extract from a response header if available.";

export type TimedPreview = ExtractPreview & { measure?: () => number };

/** A single clock tick in the web view can span many extractions. Average over
 * several ticks and use the median batch to reduce noise from GC and scheduling. */
export function batchTimeUs(run: () => void, now = () => performance.now()): number {
  const samples: number[] = [];
  for (let i = 0; i < 3; i++) {
    const wallStart = Date.now();
    const start = now();
    let count = 0, elapsed = 0;
    do {
      run();
      count++;
      elapsed = now() - start;
    } while (elapsed < 3 && count < 16384);
    // A throttled performance clock can still read zero after the entire batch.
    if (!elapsed) elapsed = Math.max(0, Date.now() - wallStart);
    if (elapsed >= 16 && count === 1) return elapsed * 1000;
    samples.push(elapsed * 1000 / count);
  }
  return samples.sort((a, b) => a - b)[1];
}

/** Reuse the exact local preview, including its response and compiled pattern.
 * Only valid previews are sampled. Avoid replaying an already expensive extraction. */
export function timedExtractor(name: string, rule: Extractor, response: PreviewResponse): TimedPreview {
  let compiled: EngineRegex | undefined;
  const compile = (pattern: string, text = "") => compiled ??= engineRegex(pattern, text);
  const run = () => previewExtractor(name, rule, response, compile);
  const start = performance.now();
  const result = run();
  const elapsed = performance.now() - start;
  if (result.unavailable || result.error) return result;
  return { ...result, measure: () => elapsed >= 16 ? elapsed * 1000 : batchTimeUs(run) };
}

export function extractionProblem(node: OutlineNode, file: string, name: string, time: ExtractionTime): Diagnostic {
  return {
    code: "slow-extractor", severity: "warning", file, line: node.line, column: 1,
    path: JSON.stringify([...node.path, "extract", name]),
    message: `Extractor “${name}” took ${formatUs(time.us)} µs in the Studio preview. ${extractionHint}`,
  };
}

export const extractorReports = Symbol("extractorReports");
export type ExtractorReports = {
  readonly request: { node: OutlineNode; file: string } | null;
  report: (node: OutlineNode, problems: Diagnostic[]) => void;
  hidden: (problem: Diagnostic) => boolean;
};
