// ==> breaktest.config.ts
// Converted from Playwright tests by `bt import-playwright`. Places to review are marked "(bt import)".
import { defineProject, env } from "breaktest";
import { authenticate } from "./flows/tests/auth.setup";
import { list, detail } from "./flows/tests/orders.spec";

export default defineProject({
  name: "project",
  profiles: {
    chromium: {
      default: true,
      http: { baseUrl: env("BASE_URL", 'https://shop.example.test') },
      browser: {
        timeout: "10s",
        context: {
          locale: 'en-GB',
        },
      },
    },
    mobile: {
      http: { baseUrl: env("BASE_URL", 'https://shop.example.test') },
      browser: {
        timeout: "10s",
        viewport: { width: 390, height: 844 },
        context: {
          isMobile: true,
          hasTouch: true,
        },
      },
    },
  },
  tests: {
    chromium: {
      duration: "10m",
      profile: "chromium",
      setup: [authenticate],
      flows: [
        { flow: list, loops: 1, stages: [{ users: 1 }] },
        { flow: detail, loops: 1, stages: [{ users: 1 }] },
      ],
    },
    mobile: {
      duration: "10m",
      profile: "mobile",
      setup: [authenticate],
      flows: [
        { flow: list, loops: 1, stages: [{ users: 1 }] },
        { flow: detail, loops: 1, stages: [{ users: 1 }] },
      ],
    },
  },
});

// ==> flows/tests/auth.setup.ts
// Converted from a Playwright test by `bt import-playwright`. Places to review are marked "(bt import)".
import { flow, expect } from "breaktest";

export const authenticate = flow({
  name: "authenticate",
}, async (vu) => {
  const page = await vu.page();
  await page.goto('/login');
  await page.getByLabel('Email').fill('alice@example.test');
  await page.getByLabel('Password').fill('not-a-real-secret');
  await page.getByRole('button', { name: 'Sign in' }).click();
  await expect(page).toHaveURL('/account');
  // TODO(bt import): storageState() with a path writes no file in bt: each user signs in in its own flow (or over HTTP with vu.post and vu.cookiesToBrowser())
  // await page.context().storageState({ path: 'playwright/.auth/user.json' });
});

// ==> flows/tests/orders.spec.ts
// Converted from a Playwright test by `bt import-playwright`. Places to review are marked "(bt import)".
import { flow, expect, env } from "breaktest";

import { LoginPage } from '../pages/login-page';

export const list = flow({
  name: "Orders › list",
}, async (vu) => {
  const page = await vu.page();
  {
    const login = new LoginPage(page);
    await login.login('alice@example.test', 'not-a-real-secret');
  }
  await page.goto('/orders');
  await expect(page.locator('.order')).toHaveCount(3);
  await page.getByRole('button', { name: 'Sign out' }).click();
});

export const detail = flow({
  name: "Orders › detail",
}, async (vu) => {
  const page = await vu.page();
  const baseURL = env("BASE_URL", 'https://shop.example.test');
  {
    const login = new LoginPage(page);
    await login.login('alice@example.test', 'not-a-real-secret');
  }
  await page.goto(`${baseURL}/orders/1`);
  await expect(page.getByTestId('status')).toHaveText('Shipped');
  await page.getByRole('button', { name: 'Sign out' }).click();
});

// ==> flows/pages/login-page.ts
// Converted from a Playwright module by `bt import-playwright`. Places to review are marked "(bt import)".
import { expect } from "breaktest";
import type { Playwright } from "breaktest";
type Locator = Playwright.Locator;
type Page = Playwright.Page;

export class LoginPage {
  readonly page: Page;
  readonly email: Locator;
  readonly password: Locator;

  constructor(page: Page) {
    this.page = page;
    this.email = page.getByLabel('Email');
    this.password = page.getByLabel('Password');
  }

  async login(user: string, password: string) {
    await this.page.goto('/login');
    await this.email.fill(user);
    await this.password.fill(password);
    await this.page.getByRole('button', { name: 'Sign in' }).click();
    await expect(this.page.getByRole('heading', { name: 'Your account' })).toBeVisible();
  }
}
