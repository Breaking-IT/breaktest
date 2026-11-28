import { flow } from "breaktest";

// A flow that drives a real browser: `vu.page()` is the user's own Playwright page.
// Run it against a Playwright browser server (see README.md).
export default flow({ name: "Browse shop" }, async (vu) => {
    const page = await vu.page();

    await vu.transaction("Open shop", async () => {
        await page.goto("/");
        await page.getByRole("heading", { name: "Products" }).waitFor();
    });
    await vu.sleep({ random: { min: "1s", max: "3s" } });

    await vu.transaction("Search", async () => {
        await page.getByPlaceholder("Search").fill(vu.vars.query);
        await page.getByRole("button", { name: "Search" }).click();
        await page.waitForURL("**/search?q=*");
    });
    await vu.sleep("2s");

    await vu.transaction("Product page", async () => {
        await page.getByRole("link", { name: "Coffee beans" }).first().click();
        await page.getByRole("button", { name: "Add to cart" }).waitFor();
    });
});
