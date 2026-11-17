import { defineProject, env } from "breaktest";
import purchase from "./purchase";

const version = env("HTTP_VERSION", "auto");
if (!["auto", "1.1", "2", "3"].includes(version))
  throw new Error("Unsupported HTTP_VERSION");

export default defineProject({
  name: "BenchMark Rust — UC1 Purchase",
  profiles: {
    default: {
      default: true,
      http: {
        baseUrl: env("baseUrl", "https://benchmark-rust.breaktest.io"),
        connectTimeout: "10s",
        responseTimeout: "60s",
        version: version as "auto" | "1.1" | "2" | "3",
      },
      headers: {
        "accept-encoding": "gzip, deflate, br, zstd",
        "accept-language": "nl-NL,nl;q=0.9,en-US;q=0.8,en;q=0.7",
        "sec-ch-ua":
          '"Chromium";v="154", "Google Chrome";v="154", "Not A(Brand";v="99"',
        "sec-ch-ua-mobile": "?0",
        "sec-ch-ua-platform": '"macOS"',
        "user-agent":
          "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/154.0.0.0 Safari/537.36",
      },
    },
  },
  tests: {
    purchase: { duration: "10m", flows: [{ flow: purchase, loops: 1 }] },
  },
});
