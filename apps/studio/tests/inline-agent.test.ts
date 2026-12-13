import test from "node:test";
import assert from "node:assert/strict";
import { Text } from "@codemirror/state";
import { codeReference } from "../src/lib/inline-agent.ts";

const doc = Text.of(["before", "first", "second", "after", "last", "outside"]);

test("a caret references its entire one-based line and two nearby lines on each side", () => {
  const pos = doc.line(3).from + 2;
  const ref = codeReference(doc, "flows/cart.ts", pos, pos);
  assert.equal(ref.location, "flows/cart.ts:3");
  assert.equal(ref.anchor, doc.line(3).to);
  assert.match(ref.message("Why?"), /^Why\?\n\nLine at flows\/cart.ts:3\nsecond\n/);
  assert.ok(ref.message("Why?").endsWith("before\nfirst\nsecond\nafter\nlast"));
});

test("a selection ending at the next line start excludes that line", () => {
  const ref = codeReference(doc, "cart.ts", doc.line(2).from + 1, doc.line(4).from);
  assert.equal(ref.location, "cart.ts:2-3");
  assert.equal(ref.anchor, doc.line(3).to);
  assert.match(ref.message("Explain"), /Selection at cart.ts:2-3\nirst\nsecond\n/);
});

test("large selections stay within the agent prompt byte limit", () => {
  const large = Text.of(["界".repeat(10000)]);
  const prompt = codeReference(large, "cart.ts", 0, large.length).message("問".repeat(2000));
  assert.match(prompt, /truncated/);
  assert.ok(Buffer.byteLength(prompt) <= 32768);
});
