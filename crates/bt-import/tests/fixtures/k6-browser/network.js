// Network throttling: k6's profiles and literal numbers, and a computed value that stays a TODO.
import { browser, networkProfiles } from 'k6/browser';

export const options = {
  scenarios: { ui: { executor: 'shared-iterations', options: { browser: { type: 'chromium' } } } },
};

export default async function () {
  const page = await browser.newPage();
  await page.throttleNetwork(networkProfiles['Slow 3G']);
  await page.goto('https://shop.example.test/');
  await page.throttleNetwork(networkProfiles['Fast 3G']);
  await page.goto('https://shop.example.test/cart');
  await page.throttleNetwork({ latency: 750, download: 250000, upload: 125000 });
  await page.goto('https://shop.example.test/checkout');
  await page.throttleNetwork({ latency: 0, download: -1, upload: -1 });
  await page.throttleNetwork(networkProfiles['No Throttling']);
  const custom = { latency: 100, download: 1000000, upload: 500000 };
  await page.throttleNetwork(custom);
  await page.throttleNetwork({ latency: 50 * 2, download: 1000, upload: 1000 });
}
