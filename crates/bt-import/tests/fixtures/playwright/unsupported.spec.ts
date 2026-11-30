import { test, expect } from '@playwright/test';
import { faker } from '@faker-js/faker';
import { helper } from './missing-helper';

for (const size of ['S', 'M']) {
  test(`size ${size}`, async ({ page }) => {
    await page.goto('https://shop.example.test/');
  });
}

test('snapshots and polls', async ({ page }, testInfo) => {
  await page.goto('https://shop.example.test/');
  await expect(page).toHaveScreenshot();
  await expect.poll(async () => (await page.title()).length).toBeGreaterThan(3);
  expect.soft(await page.title()).toBe('Shop');
  await page.screenshot({ path: 'home.png' });
  testInfo.annotations.push({ type: 'note', description: helper(faker.name) });
  test.skip(testInfo.retry > 0, 'not on retries');
});
