// N. Virginia Linux On-Demand USD rates. See docs/LOAD-GENERATORS.md.
export const hourlyCompute = { "c8g.medium": 0.03988, "t4g.medium": 0.0336 };
export const softwareRate = 1.99;
export type Size = keyof typeof hourlyCompute;

export function estimate(size: Size, count: number, marketplace: boolean) {
  const infrastructure = count * (hourlyCompute[size] + 0.005 + 8 * 0.08 / 730);
  const software = marketplace ? count * softwareRate : 0;
  return { infrastructure, software, total: infrastructure + software };
}

export const usd = new Intl.NumberFormat("en-US", {
  style: "currency", currency: "USD",
}).format;
