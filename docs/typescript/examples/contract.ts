import { flow, defineProject, type Response } from "breaktest";

export const purchase = flow({ name: "Purchase", onError: "continue", state: () => ({ cartId: "" }) }, async vu => {
    const [catalog, category] = await vu.parallel([
        () => vu.get("/products", {
            extract: { productId: { jsonpath: "$.products[0].id" } },
            check: { status: 200 },
            after(response, sample) {
                if (!response.extracted.productId) sample.fail("Missing product ID");
            },
        }),
        () => vu.get("/categories", { check: { status: 200 } }),
    ], { concurrency: 2 });
    const id: string | undefined = catalog.extracted.productId;
    const plain: Response = category;
    void plain;
    if (!id) return;
    await vu.sleep("1s");
    await vu.transaction("Checkout", async () => {
        await vu.post("/checkout", {
            json: { productId: id },
            response: "keep",
            after(response, sample) {
                const cart = response.json<{ id: string; total: number }>();
                vu.state.cartId = cart.id;
                if (!Number.isFinite(cart.total)) sample.fail("Invalid total");
            },
        });
    });
});

export default defineProject({
    profiles: { local: { http: { baseUrl: "http://localhost:3000" } } },
    tests: { smoke: { duration: "30s", profile: "local", flows: [{ flow: purchase, stages: [{ users: 1, hold: "30s" }] }] } },
});

flow({ name: "Type rejection fixtures" }, async vu => {
    // @ts-expect-error Sleep requires a duration, not k6 numeric seconds.
    await vu.sleep(1);
    // @ts-expect-error A parallel branch is a callback or a request; a pause is written as a callback.
    await vu.parallel([vu.sleep("1s")]);
    await vu.get("/async-hook", {
        // @ts-expect-error An after hook must return undefined, never a promise.
        after: async () => {},
    });
    const response = await vu.get("/typed", { extract: { id: { jsonpath: "$.id" } } });
    // @ts-expect-error Only declared extraction keys are exposed.
    response.extracted.missing;
});
