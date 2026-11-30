// ==> breaktest.config.ts
// Converted from Playwright tests by `bt import-playwright`. Places to review are marked "(bt import)".
import { defineProject } from "breaktest";
import { accountAfterAnAPILogin } from "./flows/api-login.spec";

export default defineProject({
  name: "api-login",
  tests: {
    default: {
      duration: "10m",
      flows: [
        { flow: accountAfterAnAPILogin, loops: 1, stages: [{ users: 1 }] },
      ],
    },
  },
});

// ==> flows/api-login.spec.ts
// Converted from a Playwright test by `bt import-playwright`. Places to review are marked "(bt import)".
import { flow, expect, env } from "breaktest";

export const accountAfterAnAPILogin = flow({
  name: "account after an API login",
}, async (vu) => {
  const page = await vu.page();
  const login = await vu.post('https://shop.example.test/api/login', {
    json: { user: 'alice@example.test', password: 'not-a-real-secret' },
  });
  await vu.cookiesToBrowser();
  expect(login.ok).toBeTruthy();
  const health = await vu.get('https://shop.example.test/api/health', { query: { verbose: 'true' } });
  await expect(health).toBeOK();
  expect(health.status).toBe(200);
  await page.goto(env("BASE_URL", 'https://shop.example.test/account'));
  await expect(page.getByRole('heading', { name: 'Your account' })).toBeVisible();
});
