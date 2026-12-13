import { defineProject, env } from "breaktest";
import browseShop from "./flows/browse-shop";

export default defineProject({
    name: "Browser resource benchmark",
    profiles: {
        local: {
            http: { baseUrl: env("BASE_URL", "http://127.0.0.1:8080") },
            browser: {
                viewport: { width: 1280, height: 720 },
                timeout: "15s",
                navigationTimeout: "30s",
                context: { locale: "en-US" },
            },
        },
    },
    tests: {
        load: {
            profile: "local",
            duration: "70s",
            flows: [{ flow: browseShop, stages: [{ users: 50, ramp: "10s" }], newUserEachIteration: false }],
        },
    },
});
