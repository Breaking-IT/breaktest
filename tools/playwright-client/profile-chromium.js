'use strict';
// Run separately from the benchmark. Detailed memory dumps themselves cost CPU.
// Start site.js on port 8080, then run with the pinned Playwright and its browser:
//   node profile-chromium.js <playwright-core dir> <iterations per GC> [Chromium flags...]
const { once } = require('node:events');
const { setTimeout: sleep } = require('node:timers/promises');
const [playwright, interval, ...args] = process.argv.slice(2);
const every = Number(interval);
if (!playwright || !Number.isInteger(every) || every < 1)
  throw new Error('Expected the Playwright package and a positive number of iterations per collection');
const { chromium } = require(playwright);

// The same three navigations as benchmark/flows/browse-shop.ts, without think time.
async function shop(page) {
  await page.goto('http://127.0.0.1:8080/');
  await page.getByText('Products', { exact: true }).click();
  await page.locator('.product a').first().waitFor();
  await page.getByRole('searchbox').fill('Blue');
  await page.getByRole('button', { name: 'Search' }).click();
  await page.locator('#status').getByText(/Blue/).waitFor();
  await page.locator('.product a').first().click();
  await page.locator('#add').click();
  await page.getByText('Added', { exact: true }).waitFor();
}

// Chromium reports private footprint and allocator dumps in separate trace events.
// The allocator sizes are diagnostic counters, not a partition of physical memory.
function report(events, labels) {
  const pid = events.find(e => e.name === 'process_name' && e.args.name === 'Renderer')?.pid;
  const dumps = new Map();
  for (const e of events) {
    if (e.pid !== pid || e.ph !== 'v' || !e.args.dumps) continue;
    if (!dumps.has(e.id)) dumps.set(e.id, {});
    Object.assign(dumps.get(e.id), e.args.dumps);
  }
  if (dumps.size !== labels.length)
    throw new Error(`Received ${dumps.size} renderer dumps for ${labels.length} checkpoints`);
  const mb = hex => hex === undefined ? null : Math.round(parseInt(hex, 16) / 1e5) / 10;
  console.table([...dumps.values()].map(({ process_totals, allocators }, i) => {
    const size = name => mb(allocators?.[name]?.attrs?.size?.value);
    return {
      checkpoint: labels[i],
      privateMB: mb(process_totals?.private_footprint_bytes),
      v8MB: size('v8'),
      blinkHeapMB: size('blink_gc'),
      mallocMB: size('malloc'),
      mallocLiveMB: mb(allocators?.malloc?.attrs?.allocated_objects_size?.value),
      compositorMB: size('cc'),
    };
  }));
}

async function main() {
  const browser = await chromium.launch({ args: ['--disable-audio-output', ...args] });
  try {
    const page = await browser.newPage({ viewport: { width: 1280, height: 720 }, locale: 'en-US' });
    const cdp = await page.context().newCDPSession(page);
    await cdp.send('Network.enable', { maxTotalBufferSize: 0, maxResourceBufferSize: 0, maxPostDataSize: 65536 });
    await cdp.send('PerformanceTimeline.enable', { eventTypes: ['largest-contentful-paint'] });
    await cdp.send('Page.enable');
    await cdp.send('Page.setLifecycleEventsEnabled', { enabled: true });
    const trace = await browser.newBrowserCDPSession();
    const events = [], labels = [];
    trace.on('Tracing.dataCollected', ({ value }) => {
      for (const e of value)
        if (e.ph === 'v' || e.name === 'process_name') events.push(e);
    });
    await trace.send('Tracing.start', { traceConfig: {
      includedCategories: ['disabled-by-default-memory-infra'], excludedCategories: ['*'],
      memoryDumpConfig: { triggers: [] },
    } });
    async function dump(label) {
      await sleep(180);
      const result = await trace.send('Tracing.requestMemoryDump', { levelOfDetail: 'detailed' });
      if (!result.success) throw new Error('Memory dump failed at ' + label);
      labels.push(label);
    }
    await dump('blank');
    for (let i = 1; i <= 6; i++) {
      await shop(page);
      await dump('iteration ' + i);
      if (i % every === 0) {
        await page.requestGC();
        await dump('after GC ' + i);
      }
    }
    const finished = once(trace, 'Tracing.tracingComplete');
    await trace.send('Tracing.end');
    await finished;
    report(events, labels);
  } finally {
    await browser.close();
  }
}
main().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
