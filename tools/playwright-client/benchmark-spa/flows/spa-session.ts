import { flow } from "breaktest";

export default flow({ name: "SPA session" }, async vu => {
    const page = await vu.page();
    const expectedUser = `user-${vu.id}`;
    if (!vu.state.ready) {
        await vu.transaction("SPA Login", async () => {
            await page.goto("/");
            await page.locator("#login-username").fill(expectedUser);
            await page.locator("#login-submit").click();
            await page.locator("#user-badge").waitFor();
            const actualUser = await page.locator("#user-badge").textContent();
            if (actualUser !== expectedUser) {
                throw new Error(`Expected user badge ${expectedUser}, got ${actualUser}`);
            }
            await page.locator("#catalog-grid .item-card").first().waitFor();
        });
        vu.state.ready = true;
    }

    await vu.transaction("SPA Browse & Filter", async () => {
        await page.locator('button[data-nav="/catalog"]').click();
        await page.locator("#catalog-grid .item-card").first().waitFor();
        await page.locator("#category-select").selectOption("Hardware");
        await page.locator("#search-input").fill("Blue");
        await page.locator("#search-btn").click();
        await page.locator("#catalog-status").getByText(/q="Blue"/).waitFor();
        await page.locator("#category-select").selectOption("");
        await page.locator("#search-input").fill("");
        await page.locator("#search-btn").click();
        await page.locator("#next-page").click();
        await page.locator("#catalog-status").getByText(/page 2\//).waitFor();
    });
    await vu.sleep("1s");

    await vu.transaction("SPA Item & Cart", async () => {
        await page.locator("#catalog-grid .item-link").first().click();
        await page.locator("#item-title").waitFor();
        await page.locator("#item-xhr-summary").getByText(/Stock:/).waitFor();
        await page.locator("#qty-input").fill("2");
        await page.locator("#add-to-cart").click();
        await page.locator("#cart-msg").getByText("Added 2 to cart").waitFor();
        const badge = await page.locator("#user-badge").textContent();
        if (badge !== expectedUser) {
            throw new Error(`Session isolation failed: expected ${expectedUser}, got ${badge}`);
        }
    });
    await vu.sleep("1s");

    await vu.transaction("SPA Account", async () => {
        await page.locator('button[data-nav="/account"]').click();
        await page.locator("#account-user").waitFor();
        await page.locator("#note-input").fill(`note-${vu.iteration}`);
        await page.locator("#save-note").click();
        await page.locator("#note-msg").getByText("Saved").waitFor();
        await page.locator('button[data-nav="/"]').click();
        await page.locator("#dash-user").waitFor();
    });
    await vu.sleep("1s");
});
