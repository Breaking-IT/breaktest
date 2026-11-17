// Scripted gzip HTTPS users: every user one GET per second on its own keep-alive connection.
// run.py sets the users, ramp-up and duration with `bt run --users --ramp-up --duration`;
// the defaults here are the recorded workload (2,500 users, 5 s ramp, 30 s).
import { flow, defineProject } from "breaktest";

const TOKEN = "benchmark-token-0123456789";

export const main = flow({ name: "main" }, async vu => {
    // BEGIN per-user script work (ablate.py removes this block for its no-script variant)
    const counter = Number(vu.vars.counter || "0") + 1;
    const token = vu.vars.token || TOKEN;
    const stamp = new Date().toISOString();
    const random = Math.floor(Math.random() * 1000000);
    vu.vars.counter = String(counter);
    vu.vars.stamp = stamp;
    vu.vars.encoded = btoa(token + "|" + counter + "|" + stamp + "|" + random);
    // END per-user script work
    await vu.get("/request/0", {
        name: "Request",
        extract: { token: { regex: "token=(benchmark-token-[0-9]+)" } },
        check: [
            { status: 200 },
            { contains: "END-OF-PAYLOAD" },
            { equals: TOKEN, in: { variable: "token" } },
        ],
    });
});

export default defineProject({
    name: "Scripted gzip HTTPS users",
    profiles: {
        local: {
            http: { baseUrl: "https://127.0.0.1:18443", version: "1.1" },
            headers: { "User-Agent": "benchmark-client", Accept: "application/octet-stream", "Accept-Encoding": "gzip" },
            cookies: false,
        },
    },
    tests: {
        many: {
            duration: "30s",
            profile: "local",
            flows: [{ flow: main, stages: [{ users: 2500, ramp: "5s" }], pacing: "1s" }],
        },
    },
});
