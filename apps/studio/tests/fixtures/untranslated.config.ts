import { defineProject, flow, csv } from "breaktest";

const customersRows = csv("data/customers.csv", { variables: ["email", "plan"], header: true });

export const users = flow({ name: "Users", onError: "continue" }, async (vu) => {
    Object.assign(vu.vars, customersRows.next(vu));
    // Counter "page": from 1 by 1 up to 3, then from 1 again; each user counts on its own.
    {
        const last = vu.state["counter page 1"] as number | undefined;
        const value = last === undefined || last + 1 > 3 ? 1 : last + 1;
        vu.state["counter page 1"] = value;
        vu.vars.page = String(value).padStart(3, "0");
    }
    // REVIEW(bt import): left out: ConstantTimer "Old think", disabled
    { // bt:off
    // await vu.sleep("5s");
    }
    await vu.transaction("Sign in", async () => {
        await vu.sleep("10ms");
        // TODO(bt import): translate the JSR223 pre-processor "Sign" (groovy, 2 lines) from scripts/sign-91305e1d.groovy; it ran before this request in JMeter
        // TODO(bt import): translate the JSR223 post-processor "Keep token" (groovy, 1 line) from scripts/keep_token-46ba23e7.groovy; it ran after this request in JMeter: write it in `after(response, sample) { … }`
        await vu.post("/login", {
            name: "Login",
            extract: { id: { regex: "\"id\":\"(\\w+)\"", which: "all", required: false, compat: "jmeterNames" } },
            followRedirects: false,
        });
    });
    await vu.sleep("10ms");
    // TODO(bt import): translate the JSR223 sampler "Compute totals" (groovy, 4 lines) from scripts/compute_totals-1e85b1be.groovy; until then it fails here as a transaction named after it, and the flow goes on
    await vu.transaction("Compute totals", async () => {
        throw new Error("not translated: the JSR223 sampler \"Compute totals\" (groovy, 4 lines) from scripts/compute_totals-1e85b1be.groovy");
    }).catch((error: unknown) => vu.log.warn(String(error)));
    for (const item of [vu.vars.id ?? []].flat()) {
        vu.vars.item = item;
        await vu.sleep("10ms");
        await vu.get(`/items/${vu.vars.item}`, { name: "Item", followRedirects: false });
    }
    while (String(vu.vars.state) !== "done") {
        await vu.sleep("10ms");
        await vu.get("/state", {
            name: "State",
            extract: { state: { regex: "state=(\\w+)", default: "done" } },
            followRedirects: false,
        });
    }
    // REVIEW(bt import): left out: HTTPSamplerProxy "Old page", disabled
    { // bt:off
    // await vu.get("/old", { name: "Old page", followRedirects: false });
    }
    await vu.sleep("10ms");
    await vu.get(`/list?page=${vu.vars.page}&m=${vu.vars.email}`, { name: "Page", followRedirects: false });
});

export default defineProject({
    name: "Untranslated",
    profiles: { default: { default: true, http: { baseUrl: "http://untranslated.test:8080" }, cookies: false } },
    tests: { load: { duration: "1h", flows: [{ flow: users, loops: 1 }] } },
});
