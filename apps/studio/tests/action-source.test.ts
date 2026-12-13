import assert from "node:assert/strict";
import test from "node:test";
import { actionCall, actionLocation } from "../src/lib/action-source.ts";

test("an action resolves to a registered TypeScript module and line", () => {
  const files = new Map([["flows/benchmart.ts", {}]]);
  const resolve = (file: string, line: string) => actionLocation({
    kind: "custom", sourcePath: ["@action", file, line, "waitFor"],
  }, "breaktest.config.ts", files);
  assert.deepEqual(resolve("flows/benchmart.ts", "9"), {file: "flows/benchmart.ts", line: 9, method: "waitFor"});
  assert.equal(resolve("../outside.ts", "9"), null);
  assert.equal(resolve("flows/benchmart.ts", "0"), null);
  assert.equal(resolve("flows/benchmart.ts", "2.5"), null);
});

test("show the awaited locator call including options and semicolon", () => {
  const call = 'await page.getByRole("link", { name: "AeroPods Pro ANC", exact: true }).waitFor();';
  const text = ['await vu.transaction("Product", async () => {', '    '+call+' // comment', '});'].join("\n");
  assert.equal(actionCall(text, 2, "waitFor"), call);
  assert.equal(actionCall(text, 2, "click"), null);
});

test("multiline chains, keyboard actions and web assertions preserve source expressions", () => {
  const call = 'await page\n  .getByRole("button", { name: label })\n  .click();';
  const text = [call, 'await page.keyboard.press(key);', 'await expect(locator).not.toBeVisible();'].join("\n");
  for (const line of [1, 2, 3]) assert.equal(actionCall(text, line, "click"), call);
  assert.equal(actionCall(text, 4, "keyboard.press"), 'await page.keyboard.press(key);');
  assert.equal(actionCall(text, 5, "expect"), 'await expect(locator).not.toBeVisible();');
  assert.equal(actionCall(text, 6, "click"), null);
});
