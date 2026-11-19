import { defineProject, env } from "breaktest";
import purchase from "./purchase";

const version = env("HTTP_VERSION", "auto");
if (!["auto", "1.1", "2", "3"].includes(version)) {
  throw new Error("Unsupported HTTP_VERSION");
}

export default defineProject({
  name: "Synthetic HTTP benchmark",
  profiles: {
    local: {
      default: true,
      http: {
        baseUrl: env("baseUrl", "https://127.0.0.1:18443"),
        version: version as "auto" | "1.1" | "2" | "3",
      },
    },
  },
  tests: {
    purchase: { duration: "1m", flows: [{ flow: purchase, loops: 1 }] },
  },
});
