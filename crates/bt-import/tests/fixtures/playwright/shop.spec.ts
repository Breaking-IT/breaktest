// The shop's checkout, as the team's Playwright suite runs it.
import { test, expect } from '@playwright/test';

const BASE_URL = 'https://shop.example.test';
const USER = 'alice@example.test';
const PASSWORD = 'not-a-real-secret';

test.describe('Shop', () => {
  test.use({ viewport: { width: 1600, height: 900 }, locale: 'nl-NL', actionTimeout: 15000 });

  test.beforeEach(async ({ page }) => {
    await page.goto(`${BASE_URL}/`);
    await expect(page).toHaveTitle(/Shop/);
  });

  test('checkout', async ({ page }) => {
    await test.step('Login', async () => {
      await page.getByLabel('Email').fill(USER);
      await page.getByLabel('Password').fill(PASSWORD);
      await page.getByRole('button', { name: 'Sign in' }).click();
      await expect(page).toHaveURL(/\/account/);
      await expect(page.getByRole('heading', { name: 'Your account' })).toBeVisible();
    });
    await test.step('Add to cart', async () => {
      await page.goto(`${BASE_URL}/products/42`);
      await page.getByRole('button', { name: 'Add to cart' }).click();
      await expect(page.locator('#cart-count')).toHaveText('1');
      await expect(page.getByTestId('total')).toContainText('$42.00', { timeout: 10000 });
      await expect(page.locator('.spinner')).not.toBeVisible();
    });
    await test.step('Pay', async () => {
      await page.getByRole('button', { name: 'Pay' }).click();
      await expect(page.getByTestId('order-id')).toHaveValue(/ORD-\d+/);
      await expect(page.locator('.order-line')).toHaveCount(2);
    });
    const title = await page.title();
    expect(title).toContain('Order');
    await page.close();
  });

  test('search', async ({ page }) => {
    await page.getByPlaceholder('Search').fill('lamp');
    await page.keyboard.press('Enter');
    await expect(page.getByText('3 results')).toBeVisible({ timeout: 5000 });
  });

  test.skip('wishlist', async ({ page }) => {
    await page.goto(`${BASE_URL}/wishlist`);
  });
});
