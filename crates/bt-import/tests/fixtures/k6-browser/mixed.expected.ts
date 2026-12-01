// Converted from a k6 browser script by `bt import-k6`. Places to review are marked "(bt import)".
import { flow, defineProject } from "breaktest";
import type { VU } from "breaktest";

/** REVIEW(bt import): approximated: k6/metrics' Counter, which bt does not have. Each add() is a
 *  custom sample (vu.sample) with the value as its time: their count is the count of add() calls,
 *  and count × average is the counter's total. */
class Counter {
  readonly name: string;
  constructor(name: string) {
    this.name = name;
  }
  add(vu: VU, value: number, tags?: Record<string, unknown>): void {
    vu.sample(k6MetricName(this.name, tags), k6MetricValue(value));
  }
}

/** REVIEW(bt import): approximated: k6/metrics' Gauge, which bt does not have. Each add() is a
 *  custom sample (vu.sample) with the value as its time: k6 keeps the last value, bt's summary has
 *  the samples' minimum, maximum and average. */
class Gauge {
  readonly name: string;
  constructor(name: string, _isTime?: boolean) {
    this.name = name;
  }
  add(vu: VU, value: number, tags?: Record<string, unknown>): void {
    vu.sample(k6MetricName(this.name, tags), k6MetricValue(value));
  }
}

/** REVIEW(bt import): approximated: k6/metrics' Rate, which bt does not have. Each add() is a 0 ms
 *  custom sample (vu.sample) named after the rate with `: true` or `: false` after it, as k6 counts
 *  a non-zero value as true: the rate is the share of `true` samples. A false value fails
 *  nothing, as in k6. */
class Rate {
  readonly name: string;
  constructor(name: string) {
    this.name = name;
  }
  add(vu: VU, value: unknown, tags?: Record<string, unknown>): void {
    vu.sample(`${k6MetricName(this.name, tags)}: ${value ? "true" : "false"}`, 0);
  }
}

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

/** A stand-in for an import bt does not have, used where the module loads (k6's init code). bt
 *  evaluates the module to read the project's configuration: there, and while a worker loads the
 *  module, every use of the stand-in does nothing. Once a flow uses it, it throws an error that
 *  names the import. */
function k6Missing(name: string, module: string): any {
  const running = (): boolean => {
    try {
      // `vars` answers only while a flow runs.
      (globalThis as any).vars.has("");
      return true;
    } catch {
      return false;
    }
  };
  const use = (): any => {
    if (running()) throw new Error(`${name} from ${module} has no bt equivalent: convert the code that uses it`);
    return standIn;
  };
  const standIn: any = new Proxy(function () {}, {
    get: (_, key) => (key === Symbol.toPrimitive ? () => "" : key === "then" ? undefined : use()),
    apply: () => use(),
    construct: () => use(),
  });
  return standIn;
}
// TODO(bt import): SharedArray from k6/data has no bt equivalent: a stand-in until the code that uses it is converted
const SharedArray: any = k6Missing("SharedArray", "k6/data");

// HTTP and browser in one script, with every k6/metrics kind and data loaded at init.
// Hosts and accounts are made up.
// TODO(bt import): SharedArray from k6/data has no bt equivalent
// import { SharedArray } from 'k6/data';

const accounts = new SharedArray('accounts', () => [{ name: 'shopper' }]);
const apiTime = new Trend('api_time', true);
// REVIEW(bt import): approximated: bt has no k6 Counter; each add(value) is a custom sample with the value as its time: their count is the count of add() calls and count × average is the counter's total (see the class Counter above)
const orders = new Counter('orders');
// REVIEW(bt import): approximated: bt has no k6 Rate; each add(value) is a 0 ms custom sample named after the rate with `: true` or `: false` after it (k6 counts a non-zero value as true): the rate is the share of `true` samples, and a false value fails nothing, as in k6 (see the class Rate above)
const errors = new Rate('errors');
// REVIEW(bt import): approximated: bt has no k6 Gauge; each add(value) is a custom sample with the value as its time: k6 keeps the last value, bt's summary has the samples' minimum, maximum and average (see the class Gauge above)
const cartSize = new Gauge('cart_size');
const steps = { search: new Trend('search'), basket: new Trend('basket') };

export const api = flow({
  name: "api",
  onError: "continue",
}, async (vu) => {
  const response = await vu.get('https://shop.example.test/api/products');
  apiTime.add(vu, response.duration);
  errors.add(vu, response.status !== 200);
  await check(vu, response, { 'status is 200': (r) => r.status === 200 });
  orders.add(vu, 1, { channel: 'api' });
  await vu.sleep("1s");
});

export const ui = flow({
  name: "ui",
  onError: "continue",
}, async (vu) => {
  const page = await vu.page();
  {
    await vu.transaction('Search', async () => {
      const started = Date.now();
      await page.goto('https://shop.example.test/');
      await page.locator('input[name="q"]').fill('lamp');
      await Promise.all([
        page.waitForNavigation(),
        page.locator('button[type="submit"]').click(),
      ]);
      steps.search.add(vu, Date.now() - started);
    });
    await check(vu, page, {
      'results shown': async (p) => (await p.locator('.result').count()) > 0,
    });
    const items = await page.locator('.basket .item').count();
    cartSize.add(vu, items);
    steps['basket'].add(vu, items * 10);
    console.log(accounts[0].name);
  }
});

/** k6's check(): each condition is a sample named after it; a false one fails the transaction
 *  it is in and the flow goes on. Resolves to whether every condition held. */
async function check<T>(vu: VU, value: T, conditions: Record<string, (value: T) => unknown>): Promise<boolean> {
  let passed = true;
  for (const [name, condition] of Object.entries(conditions)) {
    const ok = Boolean(await condition(value));
    vu.sample(name, 0, ok, ok ? {} : { error: `check failed: ${name}` });
    passed &&= ok;
  }
  return passed;
}

// The k6 scenarios run together, as one test.
export default defineProject({
  name: "Imported k6",
  tests: {
    scenarios: {
      duration: "10m",
      flows: [
        { flow: api, name: "api", stages: [{ users: 2 }] },
        { flow: ui, name: "ui", loops: 2 },
      ],
    },
  },
});
