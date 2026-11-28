// Converted from a k6 browser script by `bt import-k6`. Places to review are marked "(bt import)".
import { flow, defineProject } from "breaktest";
import type { VU } from "breaktest";

// Sign in through the authentication API, then use the shop signed in.

const BASE_URL = 'https://shop.example.test';
const LOCALES = ['en-US', 'nl-NL', 'de-DE'];
const USER = 'alice@example.test';
const PASSWORD = 'not-a-real-secret';
const TIMEOUT = 30000;

function pick(list: any) {
  return list[Math.floor(Math.random() * list.length)];
}

function hideWebdriver() {
  Object.defineProperty(navigator, 'webdriver', { get: () => false });
}

async function authenticate(vu: VU, context: any, user: any, password: any) {
  let url = `${BASE_URL}/api/authenticate`;
  let body = JSON.stringify({ user });
  for (let step = 0; step < 5; step++) {
    const res = await vu.post(url, { body, headers: { 'Content-Type': 'application/json' } });
    const data = res.json<any>();
    if (data.done) break;
    url = `${BASE_URL}${data.next}`;
    body = JSON.stringify({ user, password, step: data.step });
  }
  await vu.cookiesToBrowser();
}

export const convertedFlow = flow({
  name: "shop",
  onError: "continue",
  overrides: {
    browser: {
      viewport: { width: 1600, height: 900 },
      timeout: "1m",
      block: ["*.tracker.example.test", "*://cdn.ads.example.test/**", "*://cdn.ads.example.test:*/**"],
    },
  },
}, async (vu) => {
  const locale = pick(LOCALES);
  const context = await vu.browserContext();
  await context.setExtraHTTPHeaders({ 'Accept-Language': `${locale},en;q=0.5` });
  context.addInitScript(`(${hideWebdriver.toString()})();`);
  const page = await vu.page();

  await authenticate(vu, context, USER, PASSWORD);
  await vu.transaction('01_Load_account', async () => {
    await page.goto(`${BASE_URL}/account`, { waitUntil: 'load' });
    await page.waitForURL(/\/account/, { timeout: TIMEOUT });
    await page.locator('#orders').waitFor({ state: 'visible', timeout: TIMEOUT });
    await page.locator('#country select option').first().waitFor({ state: 'attached', timeout: TIMEOUT });
  });
  await vu.sleep("1s");
});

export default defineProject({
  name: "Imported k6",
  tests: {
    shop: {
      duration: "10m",
      flows: [
        { flow: convertedFlow, loops: 1, stages: [{ users: 1 }] },
      ],
    },
  },
});
