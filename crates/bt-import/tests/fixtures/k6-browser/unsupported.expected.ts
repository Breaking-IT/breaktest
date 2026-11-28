// Converted from a k6 browser script by `bt import-k6`. Places to review are marked "(bt import)".
import { flow, defineProject } from "breaktest";

// TODO(bt import): exec from k6/execution has no bt equivalent
// import exec from 'k6/execution';

export const convertedFlow = flow({
  name: "Imported k6",
  onError: "continue",
}, async (vu) => {
  const page = await vu.page();
  // TODO(bt import): k6's page.on('metric') has no Playwright equivalent; bt names the browser's request samples by method and path
  // page.on('metric', (metric) => {
  //   metric.tag({ name: 'product', matches: [{ url: /\/product\/\d+/ }] });
  // });
  // TODO(bt import): k6's page.throttleNetwork() has no Playwright equivalent
  // await page.throttleNetwork({ latency: 750, download: 250000, upload: 250000 });
  await page.goto('https://shop.example.test/');
  // TODO(bt import): k6-testing's expect() has no bt equivalent: write it as a Playwright wait or a check that throws
  // await expect(page.locator('h1')).toHaveText('Shop');
  // TODO(bt import): k6's browser.userAgent() has no Playwright equivalent
  // console.log(`iteration ${exec.scenario.iterationInTest} on ${browser.userAgent()}`);
  await vu.sleep("1s");
});

// TODO(bt import): k6 option not converted: ui: { executor: 'externally-controlled', vus: 1, maxVUs: 10, duration: '10m', options: { browser: { type: 'firefox' } }, }
// TODO(bt import): k6 option not converted: hosts: { 'shop.example.test': '127.0.0.1' }
export default defineProject({
  name: "Imported k6",
  tests: {
    default: {
      duration: "10m",
      flows: [
        { flow: convertedFlow, loops: 1 },
      ],
      // TODO(bt import): k6 threshold not converted: "browser_web_vital_lcp": "p(75)<2500"
    },
  },
});
