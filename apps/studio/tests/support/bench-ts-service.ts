// Latency of the editor's language service on a generated flow file (synthetic, no recording):
//   node --experimental-strip-types tests/support/bench-ts-service.ts [lines]
// Each row is the median and the worst of 15 runs, in milliseconds, on this thread (in the app the
// service runs in a worker, which adds a message round trip of well under a millisecond).
import { createTsService, virtualName } from "../../src/lib/ts-service.ts";
import { diskDeclarations } from "./declarations.ts";
import { generatedFlow } from "./generated-flow.ts";

const lines = Number(process.argv[2]) || 7000;
const text = generatedFlow(lines);
const file = virtualName("breaktest.config.ts");
const declarations = diskDeclarations();
const ms = (run: () => unknown) => { const t = performance.now(); run(); return performance.now() - t; };
const row = (label: string, samples: number[]) => {
  const sorted = [...samples].sort((a, b) => a - b);
  console.log(`${label.padEnd(52)} median ${sorted[sorted.length >> 1].toFixed(1).padStart(7)}   worst ${sorted.at(-1)!.toFixed(1).padStart(7)}`);
};
const repeat = (n: number, run: (i: number) => number) => Array.from({ length: n }, (_, i) => run(i));

console.log(`${text.split("\n").length} lines, ${(text.length / 1024).toFixed(0)} KB`);
const service = createTsService(declarations);
console.log(`service created and file set: ${ms(() => service.setFile(file, text)).toFixed(1)} ms`);
console.log(`first diagnostics (cold: libraries, declarations, whole file): ${ms(() => service.diagnostics(file)).toFixed(0)} ms`);
console.log(`first completion after that: ${ms(() => service.complete(file, text.indexOf("vu.sleep({ ") + 11, true)).toFixed(0)} ms`);

const places = [0.1, 0.5, 0.9].map((f) => text.indexOf("vu.sleep({ ", Math.floor(text.length * f)) + 11);
for (const [label, place] of [["start", places[0]], ["middle", places[1]], ["end", places[2]]] as const) {
  // Typing one character at a time inside vu.sleep({ … }): the edit, then the question.
  let at = place, current = text;
  const typed = (char: string) => { service.edit(file, [{ from: at, to: at, insert: char }]); at += 1; current = service.text(file)!; };
  row(`edit + completion (property of SleepDelay), ${label}`, repeat(15, (i) => ms(() => { typed("abcdefghijklmno"[i]); service.complete(file, at, false); })));
  row(`edit + hover, ${label}`, repeat(15, () => ms(() => { typed("x"); service.hover(file, at - 3); })));
  row(`edit + diagnostics (whole file re-check), ${label}`, repeat(15, () => ms(() => { typed("y"); service.diagnostics(file); })));
  service.setFile(file, text);
  void current;
}
// vu. member completion, the commonest request.
const dot = text.indexOf("vu.vars", Math.floor(text.length * 0.7)) + 3;
service.edit(file, [{ from: dot, to: dot + 4, insert: "" }]);
row("completion after `vu.` (no edit between)", repeat(15, () => ms(() => service.complete(file, dot, true))));
service.setFile(file, text);
row("diagnostics again, unchanged text", repeat(15, () => ms(() => service.diagnostics(file))));
