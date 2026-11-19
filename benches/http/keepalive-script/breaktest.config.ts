// Kept-alive users, each pacing one request: the `keepalive` test of BreakTest's
// extras/http-cpu-bench, with a script before every request that generates a fictional account reference and
// sends it as a header. compare.sh sets URL, VERSION and PACING with --param, and the users
// and duration with --users and --duration.
import { flow, defineProject, env, type Duration } from "breaktest";
import { generateIban } from "./iban";

const URL = env("URL", "http://127.0.0.1:18080/");
const VERSION = env("VERSION", "1.1") as "1.1" | "2" | "3";
const PACING = env("PACING", "200ms") as Duration;

export const get = flow({ name: "get" }, async vu => {
    await vu.get(URL, { name: "GET", headers: { "X-Iban": generateIban() } });
});

export default defineProject({
    name: "Keepalive with a script before every request",
    profiles: { local: { http: { version: VERSION } } },
    tests: {
        keepalive: { duration: "30s", profile: "local", flows: [{ flow: get, stages: [{ users: 1000, ramp: "1s" }], pacing: PACING }] },
    },
});
