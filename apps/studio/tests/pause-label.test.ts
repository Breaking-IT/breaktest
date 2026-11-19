import { test } from "node:test";
import assert from "node:assert/strict";
import { typescriptOutline, projectVariables, resolveSleeps, durationSeconds, formatSeconds } from "../src/lib/typescript-plan.ts";

const flowOf = (sleeps: string[], project = "") => `import { flow, defineProject } from "breaktest";
export const f = flow({ name: "F" }, async (vu) => {
${sleeps.map((s) => `  await vu.sleep(${s});`).join("\n")}
});
${project}`;
const pauses = (text: string) => typescriptOutline(text).outline.flatMap((n) => n.children).map((n) => [n.label, n.detail, n.kind]);
const profile = (vars: string, more = "") => `export default defineProject({ name: "P", profiles: { a: { ${more}http: { baseUrl: "http://x" } }, local: { default: true, variables: { ${vars} } } }, tests: {} });`;

test("a pause is labelled Sleep with its calculated average beside it", () => {
  const text = flowOf(['"5s"', '{ fixed: "750ms" }', '{ random: { min: "10s", max: "20s" } }', '{ gaussian: { min: "1s", max: "2s" } }', '"1m30s"', '{ random: { min: "500ms", max: "1s" } }', '"2h"']);
  assert.deepEqual(pauses(text), [
    ["Sleep", "5 s", "think"], ["Sleep", "750 ms", "think"], ["Sleep", "~15 s", "think"], ["Sleep", "~1.5 s", "think"],
    ["Sleep", "1.5 min", "think"], ["Sleep", "~750 ms", "think"], ["Sleep", "2 h", "think"],
  ]);
});

test("variables of the default profile are resolved", () => {
  const text = flowOf(["{ random: { min: vu.vars.thinkMin, max: vu.vars.thinkMax } }", 'vu.vars["wait"]', "{ fixed: vu.vars.wait }"], profile('thinkMin: "10s", thinkMax: "20s", wait: "2s"'));
  assert.deepEqual(pauses(text).map((p) => p[1]), ["~15 s", "2 s", "2 s"]);
  assert.deepEqual(projectVariables(text), { thinkMin: "10s", thinkMax: "20s", wait: "2s" });
});

test("what cannot be known without running the test says random or variable", () => {
  const text = flowOf(["{ random: { min: vu.vars.a, max: vu.vars.missing } }", "vu.vars.nowhere", "{ random: { min: vu.vars.a, max: computed() } }", "{ gaussian: { min: \"1s\", max: bound } }", "limit", "5", '"soon"'], profile('a: "1s"'));
  assert.deepEqual(pauses(text).map((p) => p[1]), ["random", "variable", "random", "random", "variable", "variable", "variable"]);
  // A profile that is not the default does not give its variables; with no default the only profile does.
  const other = flowOf(["vu.vars.t"], `export default defineProject({ name: "P", profiles: { a: { variables: { t: "3s" } }, b: { default: true, variables: { t: "7s" } } }, tests: {} });`);
  assert.deepEqual(pauses(other).map((p) => p[1]), ["7 s"]);
  const only = flowOf(["vu.vars.t"], `export default defineProject({ name: "P", profiles: { a: { variables: { t: "3s" } } }, tests: {} });`);
  assert.deepEqual(pauses(only).map((p) => p[1]), ["3 s"]);
  const two = flowOf(["vu.vars.t"], `export default defineProject({ name: "P", profiles: { a: { variables: { t: "3s" } }, b: { variables: { t: "7s" } } }, tests: {} });`);
  assert.deepEqual(pauses(two).map((p) => p[1]), ["variable"]);
});

test("a project in another file resolves the pauses of a flow once all files are read", () => {
  const outline = typescriptOutline(flowOf(["{ random: { min: vu.vars.thinkMin, max: vu.vars.thinkMax } }"])).outline;
  assert.equal(outline[0].children[0].detail, "random");
  resolveSleeps(outline, projectVariables(profile('thinkMin: "2s", thinkMax: "4s"')));
  assert.equal(outline[0].children[0].detail, "~3 s");
});

test("durations are read as the engine reads them and written compactly", () => {
  for (const [text, seconds] of [["5s", 5], ["500ms", 0.5], ["1m", 60], ["1.5s", 1.5], ["1m30s", 90], ["2h", 7200], ["0", 0], ["3min", 180]] as const) assert.equal(durationSeconds(text), seconds, text);
  for (const bad of ["", "5", "abc", "5x", "s", "1s2"]) assert.equal(durationSeconds(bad), null, bad);
  assert.deepEqual([0.75, 15, 90, 5400, 1.25, 0.0005].map(formatSeconds), ["750 ms", "15 s", "1.5 min", "1.5 h", "1.3 s", "0.5 ms"]);
});

test("sleep bounds use the configured env fallbacks without executing the project", () => {
  const text = flowOf(["{ random: { min: vu.vars.thinkMin, max: vu.vars.thinkMax } }"],
    profile('thinkMin: env("THINK_MIN", "2s"), thinkMax: env("THINK_MAX", "4s")'));
  assert.equal(pauses(text)[0][1], "~3 s");
});
