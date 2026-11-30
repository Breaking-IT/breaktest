import { test, expect } from '@playwright/test';

test('account after an API login', async ({ page, context, request }) => {
  const login = await context.request.post('https://shop.example.test/api/login', {
    data: { user: 'alice@example.test', password: 'not-a-real-secret' },
    failOnStatusCode: true,
  });
  expect(login.ok()).toBeTruthy();
  const health = await request.get('https://shop.example.test/api/health', { params: { verbose: 'true' } });
  await expect(health).toBeOK();
  expect(health.status()).toBe(200);
  await page.goto(process.env.BASE_URL ?? 'https://shop.example.test/account');
  await expect(page.getByRole('heading', { name: 'Your account' })).toBeVisible();
  await context.close();
});
