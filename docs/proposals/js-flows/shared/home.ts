// Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.
// SKETCH: shared/transactions/home.yaml as a plain function any flow can await.
// `parallel:` becomes Promise.all: both requests are in flight at once on the user's
// connections, driven by the same tokio loop. No extra threads, no extra JS contexts.

import { transaction, type VU } from "breaktest";

const api = { Accept: "application/json" } as const;

export async function home(vu: VU): Promise<string | undefined> {
    return transaction(vu, "Open homepage", async () => {
        const [, categories] = await Promise.all([
            vu.http.get("/api/home", { headers: api, check: { status: 200 } }),
            vu.http.get("/api/categories", {
                headers: api,
                extract: { categorySlug: { regex: '"slug"\\s*:\\s*"([^"]+)"', match: "random" } },
            }),
        ]);
        return categories.extracted.categorySlug;
    });
}
