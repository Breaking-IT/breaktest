// Converted from a k6 browser script by `bt import-k6`. Places to review are marked "(bt import)".
import { flow, defineProject } from "breaktest";

// A shopper opens the shop, searches and opens a product.

const BASE_URL = 'https://shop.example.test';

export const convertedFlow = flow({
  name: "Imported k6",
  onError: "continue",
}, async (vu) => {
  const page = await vu.page();

  await vu.transaction('01 Home', async () => {
    await page.goto(BASE_URL + '/', { waitUntil: 'load' });
    await page.getByRole('heading', { name: 'Products' }).waitFor();
  });
  await vu.sleep("2s");

  await vu.transaction('02 Search', async () => {
    await page.locator('#search').fill('coffee');
    await page.locator('button[type=submit]').click();
    await page.waitForURL('**/search?q=coffee');
    const results = await page.locator('.result').count();
    console.log(`found ${results} results`);
  });
  await vu.sleep(`${Math.random() * 3 + 1}s`);

  await vu.transaction('03 Product', async () => {
    await page.getByText('Coffee beans').first().click();
    await page.waitForFunction(() => document.title.includes('Coffee'), undefined, { timeout: 5000 });
  });
});

export default defineProject({
  name: "Imported k6",
  tests: {
    default: {
      duration: "10m",
      flows: [
        { flow: convertedFlow, loops: 1 },
      ],
    },
  },
});
