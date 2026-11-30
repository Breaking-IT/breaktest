// ==> breaktest.config.ts
// Converted from Playwright tests by `bt import-playwright`. Places to review are marked "(bt import)".
import { defineProject } from "breaktest";
import { snapshotsAndPolls } from "./flows/unsupported.spec";

export default defineProject({
  name: "unsupported",
  tests: {
    default: {
      duration: "10m",
      flows: [
        { flow: snapshotsAndPolls, loops: 1, stages: [{ users: 1 }] },
      ],
    },
  },
});

// ==> flows/unsupported.spec.ts
// Converted from a Playwright test by `bt import-playwright`. Places to review are marked "(bt import)".
import { flow } from "breaktest";

// TODO(bt import): @faker-js/faker is an npm or Node module, which bt does not load: replace what it gives
// import { faker } from '@faker-js/faker';
// TODO(bt import): ./missing-helper is not part of the converted project: copy it in (converted) or replace what it gives
// import { helper } from './missing-helper';

for (const size of ['S', 'M']) {
  // TODO(bt import): a test made in a loop or by other code is not converted: write a flow for it (one flow can take each value from a data file)
  // test(`size ${size}`, async ({ page }) => {
  //   await page.goto('https://shop.example.test/');
  // });
}

export const snapshotsAndPolls = flow({
  name: "snapshots and polls",
}, async (vu) => {
  const testInfo: any = {}; // TODO(bt import): TestInfo has no counterpart in bt
  const page = await vu.page();
  await page.goto('https://shop.example.test/');
  // TODO(bt import): toHaveScreenshot compares with a stored snapshot, which bt does not do
  // await expect(page).toHaveScreenshot();
  // TODO(bt import): expect.poll has no counterpart: poll in a loop with page.waitForTimeout() between tries, then throw new Error(...)
  // await expect.poll(async () => (await page.title()).length).toBeGreaterThan(3);
  if (await page.title() !== 'Shop') throw new Error("expect.soft(await page.title()).toBe('Shop') failed");
  // TODO(bt import): screenshot() with a path writes no file in bt: use the bytes it returns (a validation has a screenshot of each failure)
  // await page.screenshot({ path: 'home.png' });
  testInfo.annotations.push({ type: 'note', description: helper(faker.name) });
  if (testInfo.retry > 0) vu.stop("iteration");
});
