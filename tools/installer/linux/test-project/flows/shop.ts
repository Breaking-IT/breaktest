import { flow } from "breaktest";

export default flow({ name: "Shop" }, async (vu) => {
    const page = await vu.page();

    await vu.transaction("Home", async () => {
        await page.goto("/");
        await page.getByRole("heading", { name: "Welcome to the shop" }).waitFor();
    });
    await vu.transaction("Products", async () => {
        await page.goto("/products");
        await page.getByRole("heading", { name: "Products" }).waitFor();
        await page.locator("a[href^='/product/']").first().waitFor();
    });
});
