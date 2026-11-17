import { defineProject, env } from "breaktest";
import purchase from "./flows/purchase";

export default defineProject({
    name: "Shop purchase",
    profiles: {
        local: {
            http: { baseUrl: env("BASE_URL", "http://localhost:3000"), responseTimeout: "5s" },
            headers: { "User-Agent": "BreakTest" },
        },
    },
    tests: {
        smoke: { duration: "10s", profile: "local", flows: [{ flow: purchase, loops: 1 }] },
        load: {
            duration: "2m",
            profile: "local",
            flows: [{ flow: purchase, stages: [{ users: 10, ramp: "10s" }], pacing: "5s" }],
        },
    },
});
