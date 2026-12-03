// Converted from a k6 browser script by `bt import-k6`. Places to review are marked "(bt import)".
import { flow, defineProject, env } from "breaktest";
import type { VU } from "breaktest";

/** What each user keeps of its own (the module-level collections k6 gives every VU a copy of). */
type K6State = { startTimes: any };

/** k6/metrics' Trend: each add() is a bt custom sample (vu.sample) with the value as its time in
 *  milliseconds, named after the trend with k6's tags as its sub-metrics are (`name{tag:value}`).
 *  The samples are with the summary's custom samples. */
class Trend {
  readonly name: string;
  constructor(name: string, _isTime?: boolean) {
    this.name = name;
  }
  add(vu: VU, value: number, tags?: Record<string, unknown>): void {
    vu.sample(k6MetricName(this.name, tags), k6MetricValue(value));
  }
}

/** A k6 metric's name with its tags, as k6 writes a sub-metric: `name{tag:value,other:value}`. */
function k6MetricName(name: string, tags?: Record<string, unknown>): string {
  const pairs = Object.entries(tags ?? {}).map(([key, value]) => `${key}:${value}`);
  return pairs.length > 0 ? `${name}{${pairs.join(",")}}` : name;
}

/** A sample's time in milliseconds: a number from 0 to the most bt records. */
function k6MetricValue(value: number): number {
  return Math.min(Math.max(Number(value) || 0, 0), 2147483647);
}

// A browser journey timed with k6 custom metrics: helpers keep start times and add each page's
// time to a Trend, as k6 browser scripts often do. Hosts and accounts are made up.

const CONFIG = {
  users: [
    { username: 'tester.one', password: 'not-a-secret' },
  ],
  base: 'https://portal.example.test',
  folder: 'Quarterly report',
};

export const pages = new Trend('pages', true);

export function startTransaction(vu: VU<K6State>, name: any) {
  vu.state.startTimes[name] = Date.now();
}

export function endTransaction(vu: VU<K6State>, name: any) {
  if (vu.state.startTimes[name]) {
    const elapsed = Date.now() - vu.state.startTimes[name];
    pages.add(vu, elapsed, { page: name });
    delete vu.state.startTimes[name];
  } else {
    console.log(`Transaction '${name}' was not started.`);
  }
}

export const convertedFlow = flow({
  name: "portal",
  onError: "continue",
  state: (): K6State => ({ startTimes: {} }),
  overrides: {
    browser: {
      viewport: { width: 1600, height: 1080 },
      timeout: "15s",
      context: { ignoreHTTPSErrors: true },
    },
  },
}, async (vu) => {
  const user = CONFIG.users[vu.slotIteration % CONFIG.users.length];
  const base = env("BASE_URL", "") || CONFIG.base;
  const context = await vu.browserContext();
  await context.setHTTPCredentials({ username: user.username, password: user.password });
  const page = await vu.page();

  try {
    await startTransaction(vu, '01_Home');
    await page.goto(`${base}/home/`, { waitUntil: 'load' });
    await page.waitForSelector('.card-title');
    await endTransaction(vu, '01_Home');

    await vu.sleep("1s");

    await startTransaction(vu, '02_NewFolder');
    await page.locator('button[aria-label="New folder"]').click();
    const title = page.locator('input[name="title"]');
    await title.waitFor({ state: 'visible' });
    await title.type(CONFIG.folder);
    await title.press('Enter');
    await page.waitForSelector(`a[title="${CONFIG.folder}"]`, { timeout: 120000 });
    const href = await page.locator(`a[title="${CONFIG.folder}"]`).nth(0).getAttribute('href');
    await endTransaction(vu, '02_NewFolder');

    await startTransaction(vu, '03_OpenFolder');
    await page.goto(href, { waitUntil: 'load' });
    while (await page.locator('div.spinner').isVisible()) {
      await page.waitForTimeout(200);
    }
    await endTransaction(vu, '03_OpenFolder');
  } catch (error: any) {
    console.error(`Test failed: ${error.message}`);
    await page.screenshot();
    throw error;
  }
});

export default defineProject({
  name: "Imported k6",
  tests: {
    portal: {
      duration: "30m",
      flows: [
        { flow: convertedFlow, loops: 1, stages: [{ users: 1 }] },
      ],
    },
  },
});
