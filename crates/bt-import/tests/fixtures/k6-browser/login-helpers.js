// Sign in through a multi-step authentication API whose cookies are collected by helpers,
// then open the shop signed in.
import { browser } from 'k6/browser';
import { group } from 'k6';
import http from 'k6/http';

const AUTH_URL = 'https://auth.example.test/api/authenticate?step=';
const SHOP_URL = 'https://shop.example.test/orders/new';
const USER = 'alice@example.test';
const PASSWORD = 'not-a-real-secret';
const WAIT_TIMEOUT = 30000;
const API_HEADERS = { 'Content-Type': 'application/json', 'X-Test-Run': 'k6-fixture' };

function answer(callback) {
  switch (callback.type) {
    case 'NameCallback':
      return USER;
    case 'PasswordCallback':
      return PASSWORD;
    default:
      throw new Error(`Unhandled callback type: ${callback.type}`);
  }
}

// k6 HTTP and browser contexts keep separate cookies, so every cookie set during the API login
// is collected here and copied into the browser context afterwards.
function collectCookies(response, url, cookies) {
  const host = url.replace(/^https?:\/\//, '').split('/')[0];
  Object.values(response.cookies).flat().forEach((cookie) => {
    const browserCookie = {
      name: cookie.name,
      value: cookie.value,
      domain: cookie.domain ? cookie.domain.replace(/^\.?/, '.') : host,
      path: cookie.path || '/',
      secure: cookie.secure,
      httpOnly: cookie.http_only,
    };
    if (cookie.max_age > 0) {
      browserCookie.expires = Math.floor(Date.now() / 1000) + cookie.max_age;
    } else if (typeof cookie.expires === 'string') {
      const expires = Date.parse(cookie.expires) / 1000;
      if (Number.isFinite(expires)) browserCookie.expires = expires;
    }
    cookies.set(`${browserCookie.name};${browserCookie.domain};${browserCookie.path}`, browserCookie);
  });
}

function postStep(url, cookies, headers, data) {
  const response = http.post(url, data ? JSON.stringify(data) : null, { headers });
  if (response.status < 200 || response.status >= 300) {
    throw new Error(`authentication step answered ${response.status}`);
  }
  collectCookies(response, url, cookies);
  return response.json();
}

function signIn(cookies, headers) {
  let step = 0;
  let result = postStep(`${AUTH_URL}${step}`, cookies, headers);
  while (result.callbacks && result.callbacks.length) {
    if (step >= 5) throw new Error('too many authentication steps');
    result = postStep(`${AUTH_URL}${++step}`, cookies, headers, {
      authId: result.authId,
      callbacks: result.callbacks.map((c) => ({ ...c, value: answer(c) })),
    });
  }
  if (!result.tokenId) throw new Error('no tokenId');
}

async function authenticate(context, locale, headers) {
  const cookies = new Map();
  signIn(cookies, headers);
  if (cookies.size === 0) {
    throw new Error('Authentication did not set any cookies');
  }
  await context.addCookies([...cookies.values()]);
  await context.addCookies([
    { name: 'shop_locale', value: locale, domain: '.example.test', path: '/', secure: true },
  ]);
}

export const options = {
  scenarios: {
    orders: {
      executor: 'per-vu-iterations',
      vus: 1,
      iterations: 1,
      options: { browser: { type: 'chromium' } },
    },
  },
  blockHostnames: ['*.tracker.example.test'],
};

export default async function () {
  const locale = 'en_US';
  const context = await browser.newContext({ viewport: { width: 1600, height: 900 } });
  const page = await context.newPage();
  page.setDefaultTimeout(WAIT_TIMEOUT);
  try {
    await authenticate(context, locale, API_HEADERS);
    await group('01_NewOrder', async () => {
      await page.goto(SHOP_URL, { waitUntil: 'load' });
      await page.locator('#submit-order').waitFor({ state: 'visible', timeout: WAIT_TIMEOUT });
    });
  } finally {
    await page.close();
    await context.close();
  }
}
