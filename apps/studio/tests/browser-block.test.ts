import { test } from "node:test";
import assert from "node:assert/strict";
import { addBrowserBlock, blockPattern, flowBlockSettings, validationProfile } from "../src/lib/browser-block.ts";

test("block patterns from a request URL", () => {
  assert.equal(blockPattern("https://www.google-analytics.com/g/collect?v=2&tid=G-1", "domain"), "www.google-analytics.com");
  assert.equal(blockPattern("https://www.google-analytics.com/g/collect?v=2&tid=G-1", "path"), "www.google-analytics.com/g/collect?**");
  assert.equal(blockPattern("http://localhost:8080/api/track", "domain"), "localhost:8080");
  assert.equal(blockPattern("https://cdn.example.com:443/fonts/a.woff2#x", "path"), "cdn.example.com/fonts/a.woff2");
  assert.equal(blockPattern("https://x.example.com/a{b}?q={\"a\":1}", "path"), "x.example.com/a%7Bb%7D?**");
  assert.equal(blockPattern("wss://chat.example.com/ws?id=1", "domain"), "chat.example.com");
  assert.equal(blockPattern("wss://chat.example.com/ws?id=1", "path"), null);
  assert.equal(blockPattern("data:text/plain,hi", "domain"), null);
  assert.equal(blockPattern("not a url", "path"), null);
});

const config = `import { defineProject } from "breaktest";
export default defineProject({
  profiles: {
    local: {
      default: true,
      http: { baseUrl: "https://shop.example.com" },
    },
    acc: {
      browser: {
        block: ["google-analytics.com"],
      },
    },
  },
});
`;

test("the validation profile is the flow's, else the default", () => {
  assert.equal(validationProfile(config, null)?.label, "local");
  assert.equal(validationProfile(config, "acc")?.label, "acc");
  assert.equal(validationProfile(config, "missing"), null);
});

test("adds to a profile's block list, once", () => {
  const local = validationProfile(config, null)!;
  const next = addBrowserBlock(config, local, "www.googletagmanager.com");
  assert.match(next, /local: \{[\s\S]*browser: \{[\s\S]*block: \[[\s\S]*"www\.googletagmanager\.com"/);
  assert.equal(addBrowserBlock(next, validationProfile(next, null)!, "www.googletagmanager.com"), next);
  const acc = addBrowserBlock(config, validationProfile(config, "acc")!, "x.example.com/collect?**");
  assert.match(acc, /block: \[\s*"google-analytics\.com",\s*"x\.example\.com\/collect\?\*\*",?\s*\]/);
  assert.equal(addBrowserBlock(acc, validationProfile(acc, "acc")!, "google-analytics.com"), acc);
});

test("a flow with its own block list gets the pattern there", () => {
  const flow = `import { flow } from "breaktest";
export default flow({ name: "Shop", profile: "acc", overrides: { browser: { block: [] } } }, async (vu) => {
  const page = await vu.page();
});
`;
  const settings = flowBlockSettings(flow, "flows/shop.ts", "flows/shop.ts#default");
  assert.equal(settings.overrides, true);
  assert.equal(settings.profile, "acc");
  const next = addBrowserBlock(flow, settings.node!, "ads.example.com");
  assert.match(next, /overrides: \{ browser: \{ block: \["ads\.example\.com"\] \} \}/);

  const plain = `import { flow } from "breaktest";
export default flow({ name: "Shop" }, async (vu) => {});
`;
  const none = flowBlockSettings(plain, "flows/shop.ts", "Shop");
  assert.equal(none.overrides, false);
  assert.equal(none.profile, null);
});

test("a block list written as code is left to the code view", () => {
  const computed = config.replace(`block: ["google-analytics.com"]`, "block: BLOCKED");
  assert.throws(() => addBrowserBlock(computed, validationProfile(computed, "acc")!, "x.com"), /code/);
});
