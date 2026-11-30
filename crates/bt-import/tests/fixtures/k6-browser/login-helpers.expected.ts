// Converted from a k6 browser script by `bt import-k6`. Places to review are marked "(bt import)".
import { flow, defineProject } from "breaktest";
import type { VU } from "breaktest";

// Sign in through a multi-step authentication API whose cookies are collected by helpers,
// then open the shop signed in.

const AUTH_URL = 'https://auth.example.test/api/authenticate?step=';
const SHOP_URL = 'https://shop.example.test/orders/new';
const USER = 'alice@example.test';
const PASSWORD = 'not-a-real-secret';
const WAIT_TIMEOUT = 30000;
const API_HEADERS = { 'Content-Type': 'application/json', 'X-Test-Run': 'k6-fixture' };

function answer(callback: any) {
  switch (callback.type) {
    case 'NameCallback':
      return USER;
    case 'PasswordCallback':
      return PASSWORD;
    default:
      throw new Error(`Unhandled callback type: ${callback.type}`);
  }
}

async function postStep(vu: VU, url: any, headers: any, data?: any) {
  const response = await vu.post(url, { body: (data ? JSON.stringify(data) : null) ?? undefined, headers });
  if (response.status < 200 || response.status >= 300) {
    throw new Error(`authentication step answered ${response.status}`);
  }
  return response.json<any>();
}

async function signIn(vu: VU, headers: any) {
  let step = 0;
  let result = await postStep(vu, `${AUTH_URL}${step}`, headers);
  while (result.callbacks && result.callbacks.length) {
    if (step >= 5) throw new Error('too many authentication steps');
    result = await postStep(vu, `${AUTH_URL}${++step}`, headers, {
      authId: result.authId,
      callbacks: result.callbacks.map((c: any) => ({ ...c, value: answer(c) })),
    });
  }
  if (!result.tokenId) throw new Error('no tokenId');
}

async function authenticate(vu: VU, context: any, locale: any, headers: any) {
  await signIn(vu, headers);
  const copied = await vu.cookiesToBrowser();
  if (copied === 0) {
    throw new Error('Authentication did not set any cookies');
  }
  await context.addCookies([
    { name: 'shop_locale', value: locale, domain: '.example.test', path: '/', secure: true },
  ]);
}

export const convertedFlow = flow({
  name: "orders",
  onError: "continue",
  overrides: {
    browser: {
      viewport: { width: 1600, height: 900 },
      block: ["*.tracker.example.test"],
    },
  },
}, async (vu) => {
  const locale = 'en_US';
  const context = await vu.browserContext();
  const page = await vu.page();
  page.setDefaultTimeout(WAIT_TIMEOUT);
  await authenticate(vu, context, locale, API_HEADERS);
  await vu.transaction('01_NewOrder', async () => {
    await page.goto(SHOP_URL, { waitUntil: 'load' });
    await page.locator('#submit-order').waitFor({ state: 'visible', timeout: WAIT_TIMEOUT });
  });
});

export default defineProject({
  name: "Imported k6",
  tests: {
    orders: {
      duration: "10m",
      flows: [
        { flow: convertedFlow, loops: 1, stages: [{ users: 1 }] },
      ],
    },
  },
});
