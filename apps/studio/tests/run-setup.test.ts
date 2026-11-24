import test from "node:test";
import assert from "node:assert/strict";
import { readRunSetups, rememberRunSetup } from "../src/lib/run-setup.ts";

test("restore the latest launch per test and keep projects independent", async () => {
  const values = new Map<string, string>();
  const store = { getItem: (key: string) => values.get(key) ?? null, setItem: (key: string, value: string) => values.set(key, value) };
  const stress = { test: "stress", name: "Peak traffic", description: "Release build" };
  const smoke = { test: "smoke", name: "Quick check", description: "Baseline" };
  const history = async () => [stress, smoke, { ...stress, name: "Older run" }];
  const first = await readRunSetups(store, "shop", history);
  assert.deepEqual(first, [stress, smoke]);

  const changed = { ...smoke, name: "After deployment", description: "" };
  rememberRunSetup(store, "shop", first, changed);
  const restored = await readRunSetups(store, "shop", async () => assert.fail("unexpected catalog read"));
  assert.deepEqual(restored, [changed, stress]);
  assert.deepEqual(await readRunSetups(store, "another project", async () => []), []);
});
