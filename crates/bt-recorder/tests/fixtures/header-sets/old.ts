import { defineProject, flow } from "breaktest";

// Headers the recorded requests share.
const recordedHeaders1 = {
    accept: "*/*",
    "accept-encoding": "gzip, deflate, br",
    "accept-language": "nl-NL,nl;q=0.9",
    origin: "http://shop.test",
    priority: "u=1, i",
    referer: "http://shop.test/product/1",
    "sec-ch-ua": "\"Chromium\";v=\"153\"",
    "sec-ch-ua-mobile": "?0",
    "sec-ch-ua-platform": "\"macOS\"",
    "sec-fetch-dest": "empty",
    "sec-fetch-mode": "cors",
    "sec-fetch-site": "same-origin",
    "user-agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/153.0.0.0",
    "x-csrf-token": "m38ECtZ0vHFibtDq-GD3bFg-9Srm84XG3zAvrqQl",
};
const recordedHeaders2 = {
    accept: "*/*",
    "accept-encoding": "gzip, deflate, br",
    "accept-language": "nl-NL,nl;q=0.9",
    priority: "u=1, i",
    referer: "http://shop.test/",
    "sec-ch-ua": "\"Chromium\";v=\"153\"",
    "sec-ch-ua-mobile": "?0",
    "sec-ch-ua-platform": "\"macOS\"",
    "sec-fetch-dest": "empty",
    "sec-fetch-mode": "cors",
    "sec-fetch-site": "same-origin",
    "user-agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/153.0.0.0",
};
const recordedHeaders3 = {
    accept: "*/*",
    "accept-encoding": "gzip, deflate, br",
    "accept-language": "nl-NL,nl;q=0.9",
    priority: "u=1, i",
    referer: "http://shop.test/product/1",
    "sec-ch-ua": "\"Chromium\";v=\"153\"",
    "sec-ch-ua-mobile": "?0",
    "sec-ch-ua-platform": "\"macOS\"",
    "sec-fetch-dest": "empty",
    "sec-fetch-mode": "cors",
    "sec-fetch-site": "same-origin",
    "user-agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/153.0.0.0",
};
const recordedHeaders4 = {
    accept: "image/avif,image/*",
    "accept-encoding": "gzip, deflate, br",
    "accept-language": "nl-NL,nl;q=0.9",
    priority: "i",
    referer: "http://shop.test/",
    "sec-ch-ua": "\"Chromium\";v=\"153\"",
    "sec-ch-ua-mobile": "?0",
    "sec-ch-ua-platform": "\"macOS\"",
    "sec-fetch-dest": "image",
    "sec-fetch-mode": "no-cors",
    "sec-fetch-site": "same-origin",
    "user-agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/153.0.0.0",
};
const recordedHeaders5 = {
    accept: "image/avif,image/*",
    "accept-encoding": "gzip, deflate, br",
    "accept-language": "nl-NL,nl;q=0.9",
    priority: "i",
    referer: "http://shop.test/product/1",
    "sec-ch-ua": "\"Chromium\";v=\"153\"",
    "sec-ch-ua-mobile": "?0",
    "sec-ch-ua-platform": "\"macOS\"",
    "sec-fetch-dest": "image",
    "sec-fetch-mode": "no-cors",
    "sec-fetch-site": "same-origin",
    "user-agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/153.0.0.0",
};

export const recorded = flow({ name: "recording" }, async (vu) => {
    for (const key of ["thinkMax","thinkMin"]) { if (!Object.hasOwn(vu.state, key)) vu.state[key] = (globalThis as any).vars.get(key); }
    await vu.transaction("01_Home", async () => {
        await vu.get("/", {
            id: "home",
            headers: {
                "user-agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/153.0.0.0",
                "accept-language": "nl-NL,nl;q=0.9",
                "accept-encoding": "gzip, deflate, br",
                "sec-ch-ua": "\"Chromium\";v=\"153\"",
                "sec-ch-ua-mobile": "?0",
                "sec-ch-ua-platform": "\"macOS\"",
                accept: "text/html,application/xhtml+xml",
                priority: "u=0, i",
                "sec-fetch-dest": "document",
                "sec-fetch-mode": "navigate",
                "sec-fetch-user": "?1",
                "upgrade-insecure-requests": "1",
                "sec-fetch-site": "cross-site",
            },
        });
        await vu.get("/styles.css", {
            id: "styles",
            headers: {
                "user-agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/153.0.0.0",
                "accept-language": "nl-NL,nl;q=0.9",
                "accept-encoding": "gzip, deflate, br",
                "sec-ch-ua": "\"Chromium\";v=\"153\"",
                "sec-ch-ua-mobile": "?0",
                "sec-ch-ua-platform": "\"macOS\"",
                accept: "text/css,*/*;q=0.1",
                priority: "u=0",
                "sec-fetch-dest": "style",
                "sec-fetch-mode": "no-cors",
                "sec-fetch-site": "same-origin",
                referer: "http://shop.test/",
            },
        });
        await vu.get("/app.js", {
            id: "app",
            headers: {
                "user-agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/153.0.0.0",
                "accept-language": "nl-NL,nl;q=0.9",
                "accept-encoding": "gzip, deflate, br",
                "sec-ch-ua": "\"Chromium\";v=\"153\"",
                "sec-ch-ua-mobile": "?0",
                "sec-ch-ua-platform": "\"macOS\"",
                accept: "*/*",
                origin: "http://shop.test",
                priority: "u=1",
                "sec-fetch-dest": "script",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
                referer: "http://shop.test/",
            },
        });
        await vu.get("/api/config", {
            id: "api-config",
            headers: { ...recordedHeaders2, "content-type": "application/json" },
        });
        await vu.get("/api/csrf", {
            id: "api-csrf",
            headers: { ...recordedHeaders2, "content-type": "application/json", "x-csrf-token": "fetch" },
            extract: {
                sap_csrf_token: { from: "headers", regex: "(?i)(?:^|\\n)x-csrf-token:\\s*([^\\r\\n]+)" },
            },
        });
        await vu.get("/api/session", {
            id: "api-session",
            headers: { ...recordedHeaders2, "content-type": "application/json" },
        });
        await vu.get("/img/a0.jpg", { id: "img-a0", headers: { ...recordedHeaders4 } });
        await vu.get("/img/a1.jpg", { id: "img-a1", headers: { ...recordedHeaders4 } });
        await vu.get("/img/a2.jpg", { id: "img-a2", headers: { ...recordedHeaders4 } });
    });
    await vu.sleep({
        random: { min: String(vu.state["thinkMin"] ?? ""), max: String(vu.state["thinkMax"] ?? "") },
    });
    await vu.transaction("02_Product", async () => {
        await vu.get("/product/1", {
            id: "product",
            headers: {
                "user-agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/153.0.0.0",
                "accept-language": "nl-NL,nl;q=0.9",
                "accept-encoding": "gzip, deflate, br",
                "sec-ch-ua": "\"Chromium\";v=\"153\"",
                "sec-ch-ua-mobile": "?0",
                "sec-ch-ua-platform": "\"macOS\"",
                accept: "text/html,application/xhtml+xml",
                priority: "u=0, i",
                "sec-fetch-dest": "document",
                "sec-fetch-mode": "navigate",
                "sec-fetch-user": "?1",
                "upgrade-insecure-requests": "1",
                "sec-fetch-site": "same-origin",
                referer: "http://shop.test/",
            },
        });
        await vu.get("/styles.css", {
            id: "styles-2",
            headers: { referer: "http://shop.test/product/1" },
        });
        await vu.get("/app.js", {
            id: "app-2",
            headers: { origin: "http://shop.test", referer: "http://shop.test/product/1" },
        });
        await vu.get("/api/config", {
            id: "api-config-2",
            headers: {
                ...recordedHeaders3,
                "content-type": "application/json",
                "if-none-match": "W/\"240-GBAX\"",
            },
        });
        await vu.get("/api/products/1", {
            id: "api-products",
            headers: { ...recordedHeaders3, "content-type": "application/json" },
        });
        await vu.get("/api/products/1/reviews", {
            id: "products-reviews",
            headers: {
                "user-agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/153.0.0.0",
                "accept-encoding": "gzip, deflate, br",
                "sec-ch-ua": "\"Chromium\";v=\"153\"",
                "sec-ch-ua-mobile": "?0",
                "sec-ch-ua-platform": "\"macOS\"",
                accept: "*/*",
                priority: "u=1, i",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
                "content-type": "application/json",
                referer: "http://shop.test/product/1",
            },
        });
        await vu.get("/api/recommendations", {
            id: "api-recommendations",
            query: { productId: "1" },
            headers: { ...recordedHeaders3, "Content-Type": "application/json" },
        });
        await vu.get("/img/p0.jpg", { id: "img-p0", headers: { ...recordedHeaders5 } });
        await vu.get("/img/p1.jpg", { id: "img-p1", headers: { ...recordedHeaders5 } });
        await vu.post("/api/cart", {
            id: "post-api-cart",
            headers: { ...recordedHeaders1, ...recordedHeaders3, "content-type": "application/json" },
            body: "{\"id\":1,\"qty\":1}",
        });
        await vu.post("/api/cart/quote", {
            id: "post-cart-quote",
            headers: { ...recordedHeaders1, ...recordedHeaders3, "content-type": "application/json" },
            body: "{\"id\":1}",
        });
    });
});

export default defineProject({
    name: "recording",
    profiles: {
        recorded: {
            default: true,
            http: { baseUrl: "http://shop.test" },
            variables: { thinkMin: "1ms", thinkMax: "2ms" },
        },
    },
    tests: { recorded: { duration: "1h", flows: [{ flow: recorded, loops: 1 }] } },
});
