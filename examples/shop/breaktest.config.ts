import { defineProject } from "breaktest";
import browse from "./typescript/browse";
import checkout from "./typescript/checkout";

// See README.md for the seeded random-delay difference from the YAML baseline.
export default defineProject({
  name: "Shop",
  profiles: {
    local: {
      default: true,
      http: {
        baseUrl: "http://localhost",
        connectTimeout: "10s",
        responseTimeout: "60s",
      },
      headers: { "User-Agent": "BreakTest" },
    },
    acceptance: {
      http: {
        baseUrl: "https://shop.acceptance.example",
        connectTimeout: "10s",
        responseTimeout: "60s",
      },
      headers: { "User-Agent": "BreakTest" },
    },
  },
  tests: {
    load: {
      duration: "10m",
      profile: "acceptance",
      flows: [
        {
          flow: browse,
          name: "Browsers",
          stages: [
            { users: 10, ramp: "30s", hold: "2m" },
            { users: 20, ramp: "1m" },
          ],
          pacing: "15s",
        },
        {
          flow: checkout,
          name: "Buyers",
          model: "open",
          stages: [{ rate: "6/min", ramp: "10m" }],
          arrivals: "random",
          maxUsers: 20,
        },
      ],
    },
    smoke: {
      duration: "1m",
      flows: [
        { flow: browse, loops: 1 },
        { flow: checkout, loops: 1 },
      ],
    },
  },
});
