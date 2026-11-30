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
import { flow, expect } from "breaktest";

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
  await expect(page).toHaveTitle(/Shop/);
  await vu.transaction('Login', async () => {
    await page.getByLabel('Email').fill(USER);
    await page.getByLabel('Password').fill(PASSWORD);
    await page.getByRole('button', { name: 'Sign in' }).click();
    await expect(page).toHaveURL(/\/account/);
    await expect(page.getByRole('heading', { name: 'Your account' })).toBeVisible();
  });
  await vu.transaction('Add to cart', async () => {
    await page.goto(`${BASE_URL}/products/42`);
    await page.getByRole('button', { name: 'Add to cart' }).click();
    await expect(page.locator('#cart-count')).toHaveText('1');
    await expect(page.getByTestId('total')).toContainText('$42.00', { timeout: 10000 });
    await expect(page.locator('.spinner')).not.toBeVisible();
  });
  await vu.transaction('Pay', async () => {
    await page.getByRole('button', { name: 'Pay' }).click();
    await expect(page.getByTestId('order-id')).toHaveValue(/ORD-\d+/);
    await expect(page.locator('.order-line')).toHaveCount(2);
  });
  const title = await page.title();
  expect(title).toContain('Order');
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
  await expect(page).toHaveTitle(/Shop/);
  await page.getByPlaceholder('Search').fill('lamp');
  await page.keyboard.press('Enter');
  await expect(page.getByText('3 results')).toBeVisible({ timeout: 5000 });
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
  await expect(page).toHaveTitle(/Shop/);
  await page.goto(`${BASE_URL}/wishlist`);
});
