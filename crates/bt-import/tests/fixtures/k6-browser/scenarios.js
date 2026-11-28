import { browser } from 'k6/browser';
import { check } from 'https://jslib.k6.io/k6-utils/1.5.0/index.js';

export const options = {
  scenarios: {
    ui: {
      executor: 'ramping-vus',
      startVUs: 0,
      stages: [
        { duration: '1m', target: 5 },
        { duration: '3m', target: 5 },
        { duration: '30s', target: 0 },
      ],
      gracefulRampDown: '30s',
      options: { browser: { type: 'chromium' } },
    },
  },
  blockHostnames: ['*.analytics.example.test', 'ads.example.test'],
  thresholds: {
    browser_http_req_duration: ['p(95)<2000'],
    http_req_failed: ['rate<0.01'],
    'group_duration{group:::Checkout}': ['avg<5000'],
    checks: ['rate==1.0'],
  },
};

export default async function () {
  const context = await browser.newContext({
    viewport: { width: 1280, height: 800 },
    locale: 'nl-NL',
    timezoneID: 'Europe/Amsterdam',
  });
  const page = await context.newPage();
  page.setDefaultNavigationTimeout(45000);

  try {
    await page.goto('https://shop.example.test/checkout');
    await check(page.locator('h1'), {
      'header is Checkout': async (h1) => (await h1.textContent()) === 'Checkout',
    });
    await page.screenshot({ path: 'screenshots/checkout.png', fullPage: true });
  } finally {
    await page.close();
    await context.close();
  }
}
