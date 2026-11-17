// Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.
// SKETCH: examples/shop/flows/checkout.yaml as an imperative TypeScript flow.
// Nothing here runs yet; it shows the API shape and where each piece executes.
//
// Execution model (one V8 isolate + one context per worker thread, shared by its users):
//   - This module is evaluated ONCE per worker. Module-level values are shared by every user on
//     that worker, so treat them as constants (they are frozen after evaluation).
//   - Each virtual user is one call of the default async function. While it waits on a request
//     it is a suspended async frame (~1-2 KB plus the locals it holds), not a context or VM.
//   - `await vu.http.*` hands the request to the Rust engine (lean HTTP/1.1 / HTTP/2, TLS,
//     cookies, timers, recorder) and the worker's tokio loop resolves the promise.

import { flow, csv, transaction, type VU } from "breaktest";
import { home } from "../shared/home";
import { iban } from "../scripts/iban";

// Opened once per run, read in Rust. Each user gets its own cursor; rows stay Rust strings
// until a field is read.
const customers = csv("data/customers.csv");

// Plain objects replace shared/headers/*.yaml. Frozen, so sharing them between users is safe.
const api = { Accept: "application/json" } as const;
const json = { ...api, "Content-Type": "application/json" } as const;

export default flow({ name: "Purchase", onError: "continue" }, async (vu: VU) => {
    const customer = customers.next(vu);

    await home(vu);

    await transaction(vu, "Checkout", async () => {
        // `extract` and `check` are executed natively in Rust, exactly like the YAML version:
        // the response body is never copied into V8. Only the extracted strings come back.
        const pay = await vu.http.post("/api/checkout", {
            name: "Pay",
            headers: json,
            json: { email: customer.email, name: customer.firstName, iban: iban() },
            extract: { orderId: { jsonpath: "$.id" } },
            check: { status: [200, 201], maxDuration: "2s" },
        });

        const order = await vu.http.get(`/api/orders/${pay.extracted.orderId}`, {
            name: "Order status",
            headers: api,
        });

        // Escape hatch: reading the body in JS is allowed, but it is the moment the body is
        // materialised on the V8 heap. Fine for small responses; prefer `check` for big ones.
        const status = order.json<{ status: string }>().status;
        if (status !== "paid") {
            vu.fail(`order ${pay.extracted.orderId} is ${status}`);
        }
    });
});
