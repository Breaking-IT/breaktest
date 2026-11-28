// The browser check of test-install.sh: one headless browser flow against the local test site
// (tools/playwright-client/site.js), validated with the installed bt.
import { defineProject, env } from "breaktest";
import shop from "./flows/shop";

export default defineProject({
    name: "Installed browser check",
    profiles: {
        local: {
            http: { baseUrl: env("BASE_URL", "http://127.0.0.1:8080") },
            browser: { timeout: "15s", navigationTimeout: "30s" },
        },
    },
    tests: {
        smoke: { duration: "1m", profile: "local", flows: [{ flow: shop, loops: 1 }] },
    },
});
