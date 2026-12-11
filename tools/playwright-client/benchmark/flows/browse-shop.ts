import { flow } from "breaktest";

export default flow({ name: "Browse shop" }, async vu => {
    const page = await vu.page();
    await vu.transaction("Home", async () => {
        await page.goto("/");
    });
    await vu.sleep("1s");
    await vu.transaction("Products", async () => {
        await page.getByText("Products", { exact: true }).click();
        await page.locator(".product a").first().waitFor();
        await page.getByRole("searchbox").fill("Blue");
        await page.getByRole("button", { name: "Search" }).click();
        await page.locator("#status").getByText(/Blue/).waitFor();
    });
    await vu.sleep("1s");
    await vu.transaction("Cart", async () => {
        await page.locator(".product a").first().click();
        await page.locator("#add").click();
        await page.getByText("Added", { exact: true }).waitFor();
    });
    await vu.sleep("1s");
});
