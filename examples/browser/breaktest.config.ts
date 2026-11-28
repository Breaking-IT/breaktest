import { defineProject, env } from "breaktest";
import browseShop from "./flows/browse-shop";

export default defineProject({
    name: "Shop in a browser",
    profiles: {
        local: {
            http: { baseUrl: env("BASE_URL", "http://localhost:3000") },
            browser: {
                viewport: { width: 1280, height: 720 },
                timeout: "15s",
                navigationTimeout: "30s",
                context: { locale: "en-US" },
            },
            variables: { query: "coffee" },
        },
    },
    tests: {
        smoke: { duration: "5m", profile: "local", flows: [{ flow: browseShop, loops: 1 }] },
        load: {
            duration: "10m",
            profile: "local",
            flows: [{ flow: browseShop, stages: [{ users: 5, ramp: "1m", hold: "5m" }], pacing: "30s" }],
        },
    },
});
