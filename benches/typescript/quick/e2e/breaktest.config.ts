// End-to-end check against e2e/server.py: parallel requests, extraction from body and headers,
// shared headers, a shared transaction helper, JSON body. The server answers 418 to any
// request whose extracted values or headers are wrong.
//   python3 server.py 18431 &  bt validate . --test smoke
import { flow, defineProject, type VU } from "breaktest";

const common = { "user-agent": "UA/1" };

async function assets(vu: VU) {
    await vu.parallel([
        vu.get("/a.css", { headers: common }),
        vu.get("/b.js", { headers: common }),
    ]);
}

export const main = flow({ name: "main" }, async vu => {
    await vu.sleep("10ms");
    await vu.transaction("Login", async () => {
        await vu.parallel([
            vu.get("/login", {
                headers: common,
                extract: {
                    csrf: { regex: 'value="([^"]+)"' },
                    state: { from: "headers", regex: "x-state: (\\S+)" },
                },
            }),
            vu.get("/c.png"),
        ]);
        await assets(vu);
        await vu.get(`/next?state=${vu.vars.state}`, {
            name: "Next",
            headers: { ...common, accept: "text/html", "x-csrf": vu.vars.csrf },
            check: [{ status: 200 }],
        });
        await vu.post("/submit", { json: { csrf: vu.vars.csrf, keep: true }, check: [{ status: 200 }] });
    });
});

export default defineProject({
    name: "Shim check",
    profiles: { local: { default: true, http: { baseUrl: "http://127.0.0.1:18431" } } },
    tests: { smoke: { duration: "5s", flows: [{ flow: main, loops: 1 }] } },
});
