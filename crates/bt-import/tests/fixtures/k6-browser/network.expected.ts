// Converted from a k6 browser script by `bt import-k6`. Places to review are marked "(bt import)".
import { flow, defineProject } from "breaktest";

// Network throttling: k6's profiles and literal numbers, and a computed value that stays a TODO.

export const convertedFlow = flow({
  name: "ui",
  onError: "continue",
}, async (vu) => {
  const page = await vu.page();
  await vu.browserNetwork("3g");
  await page.goto('https://shop.example.test/');
  await vu.browserNetwork("slow4g");
  await page.goto('https://shop.example.test/cart');
  await vu.browserNetwork({ latency: "750ms", downloadKbps: 2000, uploadKbps: 1000 });
  await page.goto('https://shop.example.test/checkout');
  await vu.browserNetwork("none");
  await vu.browserNetwork("none");
  const custom = { latency: 100, download: 1000000, upload: 500000 };
  // TODO(bt import): k6's page.throttleNetwork() has no Playwright equivalent
  // await page.throttleNetwork(custom);
  // TODO(bt import): k6's page.throttleNetwork() has no Playwright equivalent
  // await page.throttleNetwork({ latency: 50 * 2, download: 1000, upload: 1000 });
});

export default defineProject({
  name: "Imported k6",
  tests: {
    ui: {
      duration: "10m",
      flows: [
        { flow: convertedFlow, loops: 1 },
      ],
    },
  },
});
