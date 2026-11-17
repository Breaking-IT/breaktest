// One user, 4 transactions of 10 GETs (40 requests per iteration), paced. run.py sets the
// pacing with `--param PACING=<ms>ms` (calibrated per run) and the length with `--duration`.
import { flow, defineProject, env, type Duration } from "breaktest";

const PACING = env("PACING", "40ms") as Duration;

export const main = flow({ name: "main", onError: "continue" }, async vu => {
    // A failed request goes on to the end of the iteration, then ends the test.
    let failed = false;
    for (let transaction = 0; transaction < 4; transaction++) {
        await vu.transaction(`Transaction ${transaction + 1}`, async () => {
            for (let request = 0; request < 10; request++) {
                const index = transaction * 10 + request;
                const response = await vu.get(`/request/${index}`, { name: `Request ${index + 1}` });
                if (!response.ok) failed = true;
            }
        });
    }
    if (failed) vu.stop("test");
});

export default defineProject({
    name: "HTTPS CPU comparison",
    profiles: {
        local: {
            http: { baseUrl: "https://127.0.0.1:18443", version: "1.1" },
            headers: { "User-Agent": "benchmark-client", Accept: "application/octet-stream" },
            cookies: false,
        },
    },
    tests: { one: { duration: "30s", profile: "local", flows: [{ flow: main, pacing: PACING }] } },
});
