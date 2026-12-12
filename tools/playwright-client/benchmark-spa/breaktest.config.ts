import { defineProject, env } from "breaktest";
import spaSession from "./flows/spa-session";

export default defineProject({
    name: "SPA browser resource benchmark",
    profiles: {
        local: {
            http: { baseUrl: env("BASE_URL", "http://127.0.0.1:8081") },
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
            duration: "190s",
            flows: [{ flow: spaSession, stages: [{ users: 50, ramp: "10s" }], newUserEachIteration: false }],
        },
    },
});
