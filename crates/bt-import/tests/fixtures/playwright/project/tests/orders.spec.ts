import { test, expect } from '@playwright/test';
import { LoginPage } from '../pages/login-page';

test.describe('Orders', () => {
  test.beforeEach(async ({ page }) => {
    const login = new LoginPage(page);
    await login.login('alice@example.test', 'not-a-real-secret');
  });

  test('list', async ({ page }) => {
    await page.goto('/orders');
    await expect(page.locator('.order')).toHaveCount(3);
  });

  test('detail', async ({ page, baseURL }) => {
    await page.goto(`${baseURL}/orders/1`);
    await expect(page.getByTestId('status')).toHaveText('Shipped');
  });

  test.afterEach(async ({ page }) => {
    await page.getByRole('button', { name: 'Sign out' }).click();
  });
});
