// ==> breaktest.config.ts
// Converted from Playwright tests by `bt import-playwright`. Places to review are marked "(bt import)".
import { defineProject } from "breaktest";
import { checkout, search, wishlist } from "./flows/shop.spec";

export default defineProject({
  name: "shop",
  tests: {
    default: {
      duration: "10m",
      flows: [
        { flow: checkout, loops: 1, stages: [{ users: 1 }] },
        { flow: search, loops: 1, stages: [{ users: 1 }] },
      ],
    },
  },
});

// ==> flows/shop.spec.ts
// Converted from a Playwright test by `bt import-playwright`. Places to review are marked "(bt import)".
import { flow } from "breaktest";

// The shop's checkout, as the team's Playwright suite runs it.

const BASE_URL = 'https://shop.example.test';
const USER = 'alice@example.test';
const PASSWORD = 'not-a-real-secret';

export const checkout = flow({
  name: "Shop › checkout",
  overrides: {
    browser: {
      viewport: { width: 1600, height: 900 },
      timeout: "15s",
      context: {
        locale: 'nl-NL',
      },
    },
  },
}, async (vu) => {
  const page = await vu.page();
  await page.goto(`${BASE_URL}/`);
  await page.waitForFunction(() => /Shop/.test(document.title));
  await vu.transaction('Login', async () => {
    await page.getByLabel('Email').fill(USER);
    await page.getByLabel('Password').fill(PASSWORD);
    await page.getByRole('button', { name: 'Sign in' }).click();
    await page.waitForURL(/\/account/);
    await page.getByRole('heading', { name: 'Your account' }).waitFor();
  });
  await vu.transaction('Add to cart', async () => {
    await page.goto(`${BASE_URL}/products/42`);
    await page.getByRole('button', { name: 'Add to cart' }).click();
    await page.locator('#cart-count').filter({ hasText: /^\s*1\s*$/ }).waitFor();
    await page.getByTestId('total').filter({ hasText: /\$42\.00/ }).waitFor({ timeout: 10000 });
    await page.locator('.spinner').waitFor({ state: "hidden" });
  });
  await vu.transaction('Pay', async () => {
    await page.getByRole('button', { name: 'Pay' }).click();
    if (!/ORD-\d+/.test(await page.getByTestId('order-id').inputValue())) throw new Error("expect(page.getByTestId('order-id')).toHaveValue(/ORD-\\d+/) failed");
    await page.locator('.order-line').nth(1).waitFor({ state: "attached" });
    if ((await page.locator('.order-line').count()) !== 2) throw new Error("expect(page.locator('.order-line')).toHaveCount(2) failed");
  });
  const title = await page.title();
  if (!title.includes('Order')) throw new Error("expect(title).toContain('Order') failed");
});

export const search = flow({
  name: "Shop › search",
  overrides: {
    browser: {
      viewport: { width: 1600, height: 900 },
      timeout: "15s",
      context: {
        locale: 'nl-NL',
      },
    },
  },
}, async (vu) => {
  const page = await vu.page();
  await page.goto(`${BASE_URL}/`);
  await page.waitForFunction(() => /Shop/.test(document.title));
  await page.getByPlaceholder('Search').fill('lamp');
  await page.keyboard.press('Enter');
  await page.getByText('3 results').waitFor({ timeout: 5000 });
});

export const wishlist = flow({
  name: "Shop › wishlist",
  overrides: {
    browser: {
      viewport: { width: 1600, height: 900 },
      timeout: "15s",
      context: {
        locale: 'nl-NL',
      },
    },
  },
}, async (vu) => {
  const page = await vu.page();
  await page.goto(`${BASE_URL}/`);
  await page.waitForFunction(() => /Shop/.test(document.title));
  await page.goto(`${BASE_URL}/wishlist`);
});
