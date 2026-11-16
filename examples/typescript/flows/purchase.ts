import { flow } from "breaktest";

export default flow({ name: "Purchase", onError: "continue" }, async vu => {
    let productId: string | undefined;
    try {
        await vu.transaction("Browse", async () => {
            await vu.parallel([
                () => vu.get("/api/products", {
                    name: "Products",
                    extract: { id: { jsonpath: "$.products[0].id" } },
                    check: { status: 200 },
                    after(response, sample) {
                        const id = response.extracted.id;
                        if (!id) sample.fail("Catalog has no product ID");
                        else if (response.status === 200) productId = id;
                    },
                }),
                () => vu.get("/api/categories", { name: "Categories", check: { status: 200 } }),
            ], { concurrency: 2 });
        });
        if (!productId) return;
        await vu.sleep("1s");
        await vu.transaction("Checkout", async () => {
            await vu.post("/api/checkout", {
                name: "Place order",
                json: { productId, quantity: 1 },
                extract: { id: { jsonpath: "$.id" } },
                check: { status: [200, 201] },
                after(response, sample) {
                    if (!response.extracted.id) sample.fail("Order ID missing");
                },
            });
        });
    } catch (error) {
        vu.log.error(error instanceof Error ? error.message : String(error));
    }
});
