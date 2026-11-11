import test from "node:test";
import assert from "node:assert/strict";
import { proposalDiff } from "../src/lib/assistant-diff.ts";
test("agent review isolates a changed region without dropping indentation", () => {
  assert.deepEqual(proposalDiff("# kept\nsteps:\n  - old\n# end", "# kept\nsteps:\n  - new\n# end"), {line:3,before:"  - old",after:"  - new",unchanged:false});
});
test("agent review includes insertions and deletions", () => {
  assert.equal(proposalDiff("a\nz", "a\nb\nc\nz").after, "b\nc");
  assert.equal(proposalDiff("a\nb\nz", "a\nz").before, "b");
  assert.equal(proposalDiff("same", "same").unchanged, true);
});
