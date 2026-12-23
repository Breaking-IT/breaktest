import catalog from "./generator-map/regions.json" with { type: "json" };

// Linux On-Demand rates in USD per hour. Storage uses a common gp3 estimate.
export const regions = Object.values(catalog).flat();
export const defaultRegion = "us-east-1";
export const softwareRate = 1.99;
export type Size = "c8g.medium" | "t4g.medium";

export function estimate(size: Size, count: number, marketplace: boolean, region = defaultRegion) {
  const rate = regions.find(r => r.id === region)?.[size];
  if (!rate) throw new Error("Missing regional EC2 rate");
  const infrastructure = count * (rate + 0.005 + 8 * 0.08 / 730);
  const software = marketplace ? count * softwareRate : 0;
  return { infrastructure, software, total: infrastructure + software };
}

export const usd = new Intl.NumberFormat("en-US", {
  style: "currency", currency: "USD",
}).format;
