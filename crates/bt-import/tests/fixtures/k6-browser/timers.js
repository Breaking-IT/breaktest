// A browser journey timed with k6 custom metrics: helpers keep start times and add each page's
// time to a Trend, as k6 browser scripts often do. Hosts and accounts are made up.
import { browser } from 'k6/browser';
import { sleep } from 'k6';

const CONFIG = {
  users: [
    { username: 'tester.one', password: 'not-a-secret' },
  ],
  base: 'https://portal.example.test',
  folder: 'Quarterly report',
};

export const options = {
  scenarios: {
    portal: {
      executor: 'per-vu-iterations',
      exec: 'default',
      vus: 1,
      iterations: 1,
      maxDuration: '30m',
      options: {
        browser: {
          type: 'chromium',
        },
      },
    },
  },
};
import { Trend } from 'k6/metrics';

const startTimes = {};
export const pages = new Trend('pages', true);

export function startTransaction(name) {
  startTimes[name] = Date.now();
}

export function endTransaction(name) {
  if (startTimes[name]) {
    const elapsed = Date.now() - startTimes[name];
    pages.add(elapsed, { page: name });
    delete startTimes[name];
  } else {
    console.log(`Transaction '${name}' was not started.`);
  }
}

export default async function () {
  const user = CONFIG.users[__ITER % CONFIG.users.length];
  const base = __ENV.BASE_URL || CONFIG.base;
  const context = await browser.newContext({
    httpCredentials: { username: user.username, password: user.password },
    viewport: { width: 1600, height: 1080 },
    ignoreHTTPSErrors: true,
  });
  context.setDefaultTimeout(15000);
  const page = await context.newPage();

  try {
    await startTransaction('01_Home');
    await page.goto(`${base}/home/`, { waitUntil: 'load' });
    await page.waitForSelector('.card-title');
    await endTransaction('01_Home');

    sleep(1);

    await startTransaction('02_NewFolder');
    await page.locator('button[aria-label="New folder"]').click();
    const title = page.locator('input[name="title"]');
    await title.waitFor({ state: 'visible' });
    await title.type(CONFIG.folder);
    await title.press('Enter');
    await page.waitForSelector(`a[title="${CONFIG.folder}"]`, { timeout: 120000 });
    const href = await page.locator(`a[title="${CONFIG.folder}"]`).nth(0).getAttribute('href');
    await endTransaction('02_NewFolder');

    await startTransaction('03_OpenFolder');
    await page.goto(href, { waitUntil: 'load' });
    while (await page.locator('div.spinner').isVisible()) {
      await page.waitForTimeout(200);
    }
    await endTransaction('03_OpenFolder');
  } catch (error) {
    console.error(`Test failed: ${error.message}`);
    await page.screenshot({ path: `error_${Date.now()}.png` });
    throw error;
  } finally {
    page.close();
  }
}
