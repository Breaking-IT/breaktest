import { browser } from 'k6/browser';
import { sleep } from 'k6';
import exec from 'k6/execution';
import { expect } from 'https://jslib.k6.io/k6-testing/0.5.0/index.js';

export const options = {
  scenarios: {
    ui: {
      executor: 'externally-controlled',
      vus: 1,
      maxVUs: 10,
      duration: '10m',
      options: { browser: { type: 'firefox' } },
    },
  },
  hosts: { 'shop.example.test': '127.0.0.1' },
  thresholds: { browser_web_vital_lcp: ['p(75)<2500'] },
};

export default async function () {
  const page = await browser.newPage();
  page.on('metric', (metric) => {
    metric.tag({ name: 'product', matches: [{ url: /\/product\/\d+/ }] });
  });
  await page.throttleNetwork({ latency: 750, download: 250000, upload: 250000 });
  await page.goto('https://shop.example.test/');
  await expect(page.locator('h1')).toHaveText('Shop');
  console.log(`iteration ${exec.scenario.iterationInTest} on ${browser.userAgent()}`);
  sleep(1);
}
