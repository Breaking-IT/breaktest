// HTTP and browser in one script, with every k6/metrics kind and data loaded at init.
// Hosts and accounts are made up.
import { browser } from 'k6/browser';
import http from 'k6/http';
import { check, group, sleep } from 'k6';
import { Counter, Gauge, Rate, Trend } from 'k6/metrics';
import { SharedArray } from 'k6/data';

const accounts = new SharedArray('accounts', () => [{ name: 'shopper' }]);
const apiTime = new Trend('api_time', true);
const orders = new Counter('orders');
const errors = new Rate('errors');
const cartSize = new Gauge('cart_size');
const steps = { search: new Trend('search'), basket: new Trend('basket') };

export const options = {
  scenarios: {
    api: {
      executor: 'constant-vus',
      exec: 'api',
      vus: 2,
      duration: '1m',
    },
    ui: {
      executor: 'shared-iterations',
      exec: 'ui',
      vus: 1,
      iterations: 2,
      options: { browser: { type: 'chromium' } },
    },
  },
};

export function api() {
  const response = http.get('https://shop.example.test/api/products');
  apiTime.add(response.timings.duration);
  errors.add(response.status !== 200);
  check(response, { 'status is 200': (r) => r.status === 200 });
  orders.add(1, { channel: 'api' });
  sleep(1);
}

export async function ui() {
  const page = await browser.newPage();
  try {
    await group('Search', async () => {
      const started = Date.now();
      await page.goto('https://shop.example.test/');
      await page.locator('input[name="q"]').fill('lamp');
      await Promise.all([
        page.waitForNavigation(),
        page.locator('button[type="submit"]').click(),
      ]);
      steps.search.add(Date.now() - started);
    });
    await check(page, {
      'results shown': async (p) => (await p.locator('.result').count()) > 0,
    });
    const items = await page.locator('.basket .item').count();
    cartSize.add(items);
    steps['basket'].add(items * 10);
    console.log(accounts[0].name);
  } finally {
    await page.close();
  }
}
