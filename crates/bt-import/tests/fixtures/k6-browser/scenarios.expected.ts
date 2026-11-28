// Converted from a k6 browser script by `bt import-k6`. Places to review are marked "(bt import)".
import { flow, defineProject } from "breaktest";
import type { VU } from "breaktest";

export const convertedFlow = flow({
  name: "ui",
  onError: "continue",
  overrides: {
    browser: {
      viewport: { width: 1280, height: 800 },
      navigationTimeout: "45s",
      block: ["*.analytics.example.test", "*://ads.example.test/**", "*://ads.example.test:*/**"],
      context: { locale: 'nl-NL', timezoneId: 'Europe/Amsterdam' },
    },
  },
}, async (vu) => {
  const context = await vu.browserContext();
  const page = await vu.page();

  await page.goto('https://shop.example.test/checkout');
  await check(vu, page.locator('h1'), {
    'header is Checkout': async (h1) => (await h1.textContent()) === 'Checkout',
  });
  await page.screenshot({ fullPage: true });
});

/** k6's check(): each condition is a sample named after it; a false one fails the transaction
 *  it is in and the flow goes on. Resolves to whether every condition held. */
async function check<T>(vu: VU, value: T, conditions: Record<string, (value: T) => unknown>): Promise<boolean> {
  let passed = true;
  for (const [name, condition] of Object.entries(conditions)) {
    const ok = Boolean(await condition(value));
    vu.sample(name, 0, ok, ok ? {} : { error: `check failed: ${name}` });
    passed &&= ok;
  }
  return passed;
}

export default defineProject({
  name: "Imported k6",
  tests: {
    ui: {
      duration: "4m30s",
      flows: [
        { flow: convertedFlow, stages: [{ users: 5, ramp: "1m" }, { users: 5, ramp: "3m" }, { users: 0, ramp: "30s" }] },
      ],
      thresholds: [
        { scope: "request", metric: "p95Ms", lt: 2000 },
        { scope: "request", metric: "errorPct", lt: 1 },
        { scope: "transaction", name: "Checkout", metric: "avgMs", lt: 5000 },
      ],
      // TODO(bt import): k6 threshold not converted: "checks": "rate==1.0"
    },
  },
});
