import type { VU } from "breaktest";

export const apiHeaders = { Accept: "application/json" } as const;

/** Returns only the extracted scalar; no response body is copied into JavaScript. */
export async function home(vu: VU): Promise<string | undefined> {
  return vu.transaction("Open homepage", async () => {
    const [, categories] = await vu.parallel([
      () =>
        vu.get("/api/home", { headers: apiHeaders, check: { status: 200 } }),
      () =>
        vu.get("/api/categories", {
          headers: apiHeaders,
          extract: {
            categorySlug: {
              regex: '"slug"\\s*:\\s*"([^"]+)"',
              match: "random",
            },
          },
        }),
    ]);
    return categories.extracted.categorySlug;
  });
}
