// Sign in through the authentication API, then use the shop signed in.
import { browser } from 'k6/browser';
import { group, sleep } from 'k6';
import http from 'k6/http';

const BASE_URL = 'https://shop.example.test';
const LOCALES = ['en-US', 'nl-NL', 'de-DE'];
const USER = 'alice@example.test';
const PASSWORD = 'not-a-real-secret';
const TIMEOUT = 30000;

function pick(list) {
  return list[Math.floor(Math.random() * list.length)];
}

function hideWebdriver() {
  Object.defineProperty(navigator, 'webdriver', { get: () => false });
}

async function authenticate(context, user, password) {
  const jar = new Map();
  let url = `${BASE_URL}/api/authenticate`;
  let body = JSON.stringify({ user });
  for (let step = 0; step < 5; step++) {
    const res = http.post(url, body, { headers: { 'Content-Type': 'application/json' } });
    for (const [name, list] of Object.entries(res.cookies)) {
      for (const cookie of list) jar.set(name, cookie);
    }
    const data = res.json();
    if (data.done) break;
    url = `${BASE_URL}${data.next}`;
    body = JSON.stringify({ user, password, step: data.step });
  }
  const cookies = [];
  for (const c of jar.values()) {
    cookies.push({
      name: c.name,
      value: c.value,
      domain: c.domain.startsWith('.') ? c.domain : '.' + c.domain,
      path: c.path || '/',
    });
  }
  await context.addCookies(cookies);
}

export const options = {
  scenarios: {
    shop: {
      executor: 'per-vu-iterations',
      exec: 'default',
      vus: 1,
      iterations: 1,
      options: { browser: { type: 'chromium' } },
    },
  },
  blockHostnames: ['*.tracker.example.test', 'cdn.ads.example.test'],
};

export default async function () {
  const locale = pick(LOCALES);
  const context = await browser.newContext({
    viewport: { width: 1600, height: 900 },
    extraHTTPHeaders: { 'Accept-Language': `${locale},en;q=0.5` },
  });
  context.addInitScript(`(${hideWebdriver.toString()})();`);
  const page = await context.newPage();
  page.setDefaultTimeout(60000);

  try {
    await authenticate(context, USER, PASSWORD);
    await group('01_Load_account', async () => {
      await page.goto(`${BASE_URL}/account`, { waitUntil: 'load' });
      await page.waitForURL(/\/account/, { timeout: TIMEOUT });
      await page.locator('#orders').waitFor({ state: 'visible', timeout: TIMEOUT });
      await page.locator('#country select option').first().waitFor({ state: 'attached', timeout: TIMEOUT });
    });
    sleep(1);
  } finally {
    await page.close();
    await context.close();
  }
}
