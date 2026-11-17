// Kept-alive users, each pacing one request: the `keepalive` test of BreakTest's
// extras/http-cpu-bench. compare.sh sets URL, VERSION and PACING with --param, and the users
// and duration with --users and --duration.
import { flow, defineProject, env, type Duration } from "breaktest";

const URL = env("URL", "http://127.0.0.1:18080/");
const VERSION = env("VERSION", "1.1") as "1.1" | "2" | "3";
const PACING = env("PACING", "200ms") as Duration;

export const get = flow({ name: "get" }, async vu => {
    await vu.get(URL, { name: "GET" });
});

export default defineProject({
    name: "Keepalive",
    profiles: { local: { http: { version: VERSION } } },
    tests: {
        keepalive: { duration: "30s", profile: "local", flows: [{ flow: get, stages: [{ users: 1000, ramp: "1s" }], pacing: PACING }] },
    },
});
