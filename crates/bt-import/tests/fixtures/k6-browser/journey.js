// A shopper opens the shop, searches and opens a product.
import { browser } from 'k6/browser';
import { group, sleep } from 'k6';

const BASE_URL = 'https://shop.example.test';

export default async function () {
  const page = await browser.newPage();

  await group('01 Home', async () => {
    await page.goto(BASE_URL + '/', { waitUntil: 'load' });
    await page.getByRole('heading', { name: 'Products' }).waitFor();
  });
  sleep(2);

  await group('02 Search', async () => {
    await page.locator('#search').fill('coffee');
    await page.locator('button[type=submit]').click();
    await page.waitForURL('**/search?q=coffee');
    const results = await page.locator('.result').count();
    console.log(`found ${results} results`);
  });
  sleep(Math.random() * 3 + 1);

  await group('03 Product', async () => {
    await page.getByText('Coffee beans').first().click();
    await page.waitForFunction(() => document.title.includes('Coffee'), { timeout: 5000 });
  });

  await page.close();
}
