// Migrated from purchase.yaml; preserve the YAML for historical evidence.
// Random think time uses the native per-user seeded stream.
import { flow, env } from "breaktest";
import { generateCard } from "./typescript/card";

export const defaults: Record<string, string> = {
  credential: "perf@test.com",
  credential_2: "demo@benchmart.test",
  loginPassword: "demo123",
  thinkTimeMin: "2500",
  thinkTimeMax: "7500",
  baseUrl: "https://benchmark-rust.breaktest.io",
  creditCardNumber: "",
  creditCardExpiry: "",
  creditCardCvv: "",
  previousResponse: "",
};
export default flow<Record<string, string | undefined>>(
  {
    name: "purchase",
    state: () =>
      Object.fromEntries(
        Object.entries(defaults).map(([key, value]) => [key, env(key, value)]),
      ),
  },
  async (vu) => {
    await vu.transaction("01_OpenHomepage", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      await vu.request("GET", "/", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "cross-site",
          "sec-fetch-user": "?1",
          "upgrade-insecure-requests": "1",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/styles.css", {
              headers: {
                accept: "text/css,*/*;q=0.1",
                priority: "u=0",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "style",
                "sec-fetch-mode": "no-cors",
                "sec-fetch-site": "same-origin",
              },
              query: { v: "4" },
            });
          },
          async () => {
            await vu.request("GET", "/app.js", {
              headers: {
                accept: "*/*",
                origin: String(vu.state["baseUrl"] ?? ""),
                priority: "u=1",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "script",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
              query: { v: "4" },
            });
          },
        ],
        { concurrency: 6 },
      );
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/csrf", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 6 },
      );
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/home", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
              check: [{ contains: "Refresh your workspace" }],
            });
          },
          async () => {
            await vu.request("GET", "/api/categories", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 6 },
      );
      await vu.request("GET", "/assets/photos/aeropods-pro-anc.jpg", {
        headers: {
          accept:
            "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
          priority: "i",
          referer: String(vu.state["baseUrl"] ?? "") + "/",
          "sec-fetch-dest": "image",
          "sec-fetch-mode": "no-cors",
          "sec-fetch-site": "same-origin",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/assets/photos/pulse-smartwatch-s4.jpg", {
              headers: {
                accept:
                  "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                priority: "i",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "image",
                "sec-fetch-mode": "no-cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/assets/photos/frame-14-laptop.jpg", {
              headers: {
                accept:
                  "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                priority: "i",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "image",
                "sec-fetch-mode": "no-cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/assets/photos/luna-arc-floor-lamp.jpg", {
              headers: {
                accept:
                  "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                priority: "i",
                referer: String(vu.state["baseUrl"] ?? "") + "/",
                "sec-fetch-dest": "image",
                "sec-fetch-mode": "no-cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 6 },
      );
    });
    await vu.transaction("02_OpenCategory", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      await vu.request("GET", "/category/electronics", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "same-origin",
          "sec-fetch-user": "?1",
          "upgrade-insecure-requests": "1",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/category/electronics",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/category/electronics",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/category/electronics",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/csrf", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/category/electronics",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 6 },
      );
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/products", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/category/electronics",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
              query: { category: "electronics", limit: "32" },
              check: [{ contains: '"category":"electronics"' }],
            });
          },
          async () => {
            await vu.request("GET", "/api/categories", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/category/electronics",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 6 },
      );
      await vu.request("GET", "/assets/products/beam-mini-projector-1.svg", {
        headers: {
          accept:
            "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
          priority: "i",
          referer: String(vu.state["baseUrl"] ?? "") + "/category/electronics",
          "sec-fetch-dest": "image",
          "sec-fetch-mode": "no-cors",
          "sec-fetch-site": "same-origin",
        },
      });
    });
    await vu.transaction("03_OpenProduct", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      await vu.request("GET", "/product/1", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/category/electronics",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "same-origin",
          "sec-fetch-user": "?1",
          "upgrade-insecure-requests": "1",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/product/1",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/product/1",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/product/1",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/csrf", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/product/1",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 100 },
      );
      await vu.request("GET", "/api/products/1", {
        headers: {
          accept: "*/*",
          "content-type": "application/json",
          priority: "u=1, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/product/1",
          "sec-fetch-dest": "empty",
          "sec-fetch-mode": "cors",
          "sec-fetch-site": "same-origin",
        },
        check: [
          {
            contains:
              "Wireless over-ear headphones with adaptive noise cancellation.",
          },
        ],
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/products/1/reviews", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/product/1",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/recommendations", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/product/1",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
              query: { productId: "1" },
            });
          },
        ],
        { concurrency: 100 },
      );
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/assets/products/aeropods-pro-anc-2.svg", {
              headers: {
                accept:
                  "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                priority: "i",
                referer: String(vu.state["baseUrl"] ?? "") + "/product/1",
                "sec-fetch-dest": "image",
                "sec-fetch-mode": "no-cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/assets/products/aeropods-pro-anc-3.svg", {
              headers: {
                accept:
                  "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                priority: "i",
                referer: String(vu.state["baseUrl"] ?? "") + "/product/1",
                "sec-fetch-dest": "image",
                "sec-fetch-mode": "no-cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 100 },
      );
    });
    await vu.transaction("04_OpenCart", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      await vu.request("GET", "/cart", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/product/1",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "same-origin",
          "sec-fetch-user": "?1",
          "upgrade-insecure-requests": "1",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/cart",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/cart",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/cart",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/csrf", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/cart",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 100 },
      );
      await vu.request("POST", "/api/cart/quote", {
        headers: {
          accept: "*/*",
          "content-type": "application/json",
          origin: String(vu.state["baseUrl"] ?? ""),
          priority: "u=1, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/cart",
          "sec-fetch-dest": "empty",
          "sec-fetch-mode": "cors",
          "sec-fetch-site": "same-origin",
        },
        body: '{"shippingMethod":"standard","items":[{"productId":1,"quantity":1}]}',
        check: [{ contains: '"name":"AeroPods Pro ANC"' }],
      });
    });
    await vu.transaction("05_ContinueToCheckout", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      await vu.request("GET", "/checkout/details", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/cart",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "same-origin",
          "sec-fetch-user": "?1",
          "upgrade-insecure-requests": "1",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/details",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/details",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/details",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            {
              const response = await vu.request("GET", "/api/csrf", {
                headers: {
                  accept: "*/*",
                  "content-type": "application/json",
                  priority: "u=1, i",
                  referer:
                    String(vu.state["baseUrl"] ?? "") + "/checkout/details",
                  "sec-fetch-dest": "empty",
                  "sec-fetch-mode": "cors",
                  "sec-fetch-site": "same-origin",
                },
                extract: { sap_csrf_token: { header: "x-csrf-token" } },
              });
              vu.state["sap_csrf_token"] = response.extracted["sap_csrf_token"];
            }
          },
        ],
        { concurrency: 100 },
      );
      await vu.request("POST", "/api/cart/quote", {
        headers: {
          accept: "*/*",
          "content-type": "application/json",
          origin: String(vu.state["baseUrl"] ?? ""),
          priority: "u=1, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/checkout/details",
          "sec-fetch-dest": "empty",
          "sec-fetch-mode": "cors",
          "sec-fetch-site": "same-origin",
        },
        body: '{"shippingMethod":"standard","items":[{"productId":1,"quantity":1}]}',
        response: "keep",
        check: [{ contains: '"name":"AeroPods Pro ANC"' }],
        after(response) {
          vu.state.previousResponse = response.text();
        },
      });
    });
    await vu.transaction("06_ContinueToDelivery", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      vu.log.info(
        "Previous response body: " + (vu.state.previousResponse ?? ""),
      );
      await vu.request("POST", "/api/checkout/validate", {
        headers: {
          accept: "*/*",
          "content-type": "application/json",
          origin: String(vu.state["baseUrl"] ?? ""),
          priority: "u=1, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/checkout/details",
          "sec-fetch-dest": "empty",
          "sec-fetch-mode": "cors",
          "sec-fetch-site": "same-origin",
          "x-csrf-token": String(vu.state["sap_csrf_token"] ?? ""),
        },
        body:
          '{"customer":{"firstName":"Perf","lastName":"Tester","email":"' +
          String(vu.state["credential"] ?? "") +
          '","phone":"","address":"perfstreet","houseNumber":"1","postalCode":"1000AA","city":"Amsterdam","country":"Netherlands"}}',
        check: [{ contains: '"valid":true' }],
      });
      await vu.request("GET", "/checkout/delivery", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/checkout/details",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "same-origin",
          "sec-fetch-user": "?1",
          "upgrade-insecure-requests": "1",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/delivery",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/delivery",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/delivery",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/csrf", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/delivery",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 100 },
      );
      await vu.request("POST", "/api/cart/quote", {
        headers: {
          accept: "*/*",
          "content-type": "application/json",
          origin: String(vu.state["baseUrl"] ?? ""),
          priority: "u=1, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/checkout/delivery",
          "sec-fetch-dest": "empty",
          "sec-fetch-mode": "cors",
          "sec-fetch-site": "same-origin",
        },
        body: '{"shippingMethod":"standard","items":[{"productId":1,"quantity":1}]}',
      });
      await vu.request("GET", "/api/shipping/options", {
        headers: {
          accept: "*/*",
          "content-type": "application/json",
          priority: "u=1, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/checkout/delivery",
          "sec-fetch-dest": "empty",
          "sec-fetch-mode": "cors",
          "sec-fetch-site": "same-origin",
        },
        query: { subtotal: "129.95" },
      });
      await vu.request("POST", "/api/cart/quote", {
        headers: {
          accept: "*/*",
          "content-type": "application/json",
          origin: String(vu.state["baseUrl"] ?? ""),
          priority: "u=1, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/checkout/delivery",
          "sec-fetch-dest": "empty",
          "sec-fetch-mode": "cors",
          "sec-fetch-site": "same-origin",
        },
        body: '{"shippingMethod":"standard","items":[{"productId":1,"quantity":1}]}',
      });
    });
    await vu.transaction("07_ContinueToPayment", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      await vu.request("GET", "/checkout/payment", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/checkout/delivery",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "same-origin",
          "sec-fetch-user": "?1",
          "upgrade-insecure-requests": "1",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/payment",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/payment",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/payment",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            {
              const response = await vu.request("GET", "/api/csrf", {
                headers: {
                  accept: "*/*",
                  "content-type": "application/json",
                  priority: "u=1, i",
                  referer:
                    String(vu.state["baseUrl"] ?? "") + "/checkout/payment",
                  "sec-fetch-dest": "empty",
                  "sec-fetch-mode": "cors",
                  "sec-fetch-site": "same-origin",
                },
                extract: { sap_csrf_token_2: { header: "x-csrf-token" } },
              });
              vu.state["sap_csrf_token_2"] =
                response.extracted["sap_csrf_token_2"];
            }
          },
        ],
        { concurrency: 100 },
      );
      await vu.request("POST", "/api/cart/quote", {
        headers: {
          accept: "*/*",
          "content-type": "application/json",
          origin: String(vu.state["baseUrl"] ?? ""),
          priority: "u=1, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/checkout/payment",
          "sec-fetch-dest": "empty",
          "sec-fetch-mode": "cors",
          "sec-fetch-site": "same-origin",
        },
        body: '{"shippingMethod":"standard","items":[{"productId":1,"quantity":1}]}',
        check: [{ contains: '"name":"AeroPods Pro ANC"' }],
      });
    });
    await vu.transaction("08_PayAndPlaceOrder", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      Object.assign(vu.state, generateCard());
      {
        const response = await vu.request("POST", "/api/payments", {
          headers: {
            accept: "*/*",
            "content-type": "application/json",
            origin: String(vu.state["baseUrl"] ?? ""),
            priority: "u=1, i",
            referer: String(vu.state["baseUrl"] ?? "") + "/checkout/payment",
            "sec-fetch-dest": "empty",
            "sec-fetch-mode": "cors",
            "sec-fetch-site": "same-origin",
            "x-csrf-token": String(vu.state["sap_csrf_token_2"] ?? ""),
          },
          body:
            '{"cardName":"Perf Tester","cardNumber":"' +
            String(vu.state["creditCardNumber"] ?? "") +
            '","expiry":"12/30","cvc":"123"}',
          extract: {
            sap_csrf_token_3: { header: "x-csrf-token" },
            json_token: { jsonpath: "$.token" },
          },
        });
        vu.state["sap_csrf_token_3"] = response.extracted["sap_csrf_token_3"];
        vu.state["json_token"] = response.extracted["json_token"];
      }
      {
        const response = await vu.request("POST", "/api/orders", {
          headers: {
            accept: "*/*",
            "content-type": "application/json",
            origin: String(vu.state["baseUrl"] ?? ""),
            priority: "u=1, i",
            referer: String(vu.state["baseUrl"] ?? "") + "/checkout/payment",
            "sec-fetch-dest": "empty",
            "sec-fetch-mode": "cors",
            "sec-fetch-site": "same-origin",
            "x-csrf-token": String(vu.state["sap_csrf_token_3"] ?? ""),
          },
          body:
            '{"customer":{"firstName":"Perf","lastName":"Tester","email":"' +
            String(vu.state["credential"] ?? "") +
            '","phone":"","address":"perfstreet","houseNumber":"1","postalCode":"1000AA","city":"Amsterdam","country":"Netherlands"},"shippingMethod":"standard","paymentToken":"' +
            String(vu.state["json_token"] ?? "") +
            '","items":[{"productId":1,"quantity":1}]}',
          extract: {
            orderNumber: { regex: '"orderNumber"\\s*:\\s*"([^"]+)"' },
          },
          check: [{ contains: '"statusLabel":"Order is being processed"' }],
        });
        vu.state["orderNumber"] = response.extracted["orderNumber"];
      }
      await vu.request("GET", "/checkout/complete", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/checkout/payment",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "same-origin",
          "sec-fetch-user": "?1",
          "upgrade-insecure-requests": "1",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/complete",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/complete",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/complete",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/csrf", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") + "/checkout/complete",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 100 },
      );
    });
    await vu.transaction("09_ViewOrders", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      await vu.request("GET", "/account/orders", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/checkout/complete",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "same-origin",
          "sec-fetch-user": "?1",
          "upgrade-insecure-requests": "1",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
              check: [{ contains: '"authenticated":false,"user":null' }],
            });
          },
          async () => {
            await vu.request("GET", "/api/csrf", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 100 },
      );
      await vu.request("GET", "/login", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "same-origin",
          "upgrade-insecure-requests": "1",
        },
        query: { returnTo: "/account/orders" },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") +
                  "/login?returnTo=%2Faccount%2Forders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") +
                  "/login?returnTo=%2Faccount%2Forders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") +
                  "/login?returnTo=%2Faccount%2Forders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            {
              const response = await vu.request("GET", "/api/csrf", {
                headers: {
                  accept: "*/*",
                  "content-type": "application/json",
                  priority: "u=1, i",
                  referer:
                    String(vu.state["baseUrl"] ?? "") +
                    "/login?returnTo=%2Faccount%2Forders",
                  "sec-fetch-dest": "empty",
                  "sec-fetch-mode": "cors",
                  "sec-fetch-site": "same-origin",
                },
                extract: { sap_csrf_token_4: { header: "x-csrf-token" } },
              });
              vu.state["sap_csrf_token_4"] =
                response.extracted["sap_csrf_token_4"];
            }
          },
        ],
        { concurrency: 100 },
      );
    });
    await vu.transaction("10_SignIn", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      await vu.request("POST", "/api/login", {
        headers: {
          accept: "*/*",
          "content-type": "application/json",
          origin: String(vu.state["baseUrl"] ?? ""),
          priority: "u=1, i",
          referer:
            String(vu.state["baseUrl"] ?? "") +
            "/login?returnTo=%2Faccount%2Forders",
          "sec-fetch-dest": "empty",
          "sec-fetch-mode": "cors",
          "sec-fetch-site": "same-origin",
          "x-csrf-token": String(vu.state["sap_csrf_token_4"] ?? ""),
        },
        body:
          '{"email":"' +
          String(vu.state["credential_2"] ?? "") +
          '","password":"' +
          String(vu.state["loginPassword"] ?? "") +
          '"}',
        check: [{ contains: "Welcome back to BenchMart." }],
      });
      await vu.request("GET", "/account/orders", {
        headers: {
          accept:
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
          priority: "u=0, i",
          referer:
            String(vu.state["baseUrl"] ?? "") +
            "/login?returnTo=%2Faccount%2Forders",
          "sec-fetch-dest": "document",
          "sec-fetch-mode": "navigate",
          "sec-fetch-site": "same-origin",
          "sec-fetch-user": "?1",
          "upgrade-insecure-requests": "1",
        },
      });
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/csrf", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 100 },
      );
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/account/summary", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/account/orders", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
              query: { status: "active" },
            });
          },
          async () => {
            await vu.request("GET", "/api/account/orders", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
              query: { status: "history" },
            });
          },
        ],
        { concurrency: 100 },
      );
      await vu.parallel(
        [
          async () => {
            await vu.request(
              "GET",
              "/assets/products/summit-trekkingrugzak-38l-1.svg",
              {
                headers: {
                  accept:
                    "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                  priority: "i",
                  referer:
                    String(vu.state["baseUrl"] ?? "") + "/account/orders",
                  "sec-fetch-dest": "image",
                  "sec-fetch-mode": "no-cors",
                  "sec-fetch-site": "same-origin",
                },
              },
            );
          },
          async () => {
            await vu.request(
              "GET",
              "/assets/products/nova-polarized-sunglasses-1.svg",
              {
                headers: {
                  accept:
                    "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                  priority: "i",
                  referer:
                    String(vu.state["baseUrl"] ?? "") + "/account/orders",
                  "sec-fetch-dest": "image",
                  "sec-fetch-mode": "no-cors",
                  "sec-fetch-site": "same-origin",
                },
              },
            );
          },
          async () => {
            await vu.request(
              "GET",
              "/assets/products/paper-trail-planner-2026-1.svg",
              {
                headers: {
                  accept:
                    "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                  priority: "i",
                  referer:
                    String(vu.state["baseUrl"] ?? "") + "/account/orders",
                  "sec-fetch-dest": "image",
                  "sec-fetch-mode": "no-cors",
                  "sec-fetch-site": "same-origin",
                },
              },
            );
          },
          async () => {
            await vu.request(
              "GET",
              "/assets/products/balance-houten-loopfiets-1.svg",
              {
                headers: {
                  accept:
                    "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                  priority: "i",
                  referer:
                    String(vu.state["baseUrl"] ?? "") + "/account/orders",
                  "sec-fetch-dest": "image",
                  "sec-fetch-mode": "no-cors",
                  "sec-fetch-site": "same-origin",
                },
              },
            );
          },
          async () => {
            await vu.request(
              "GET",
              "/assets/products/calm-skincare-set-1.svg",
              {
                headers: {
                  accept:
                    "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                  priority: "i",
                  referer:
                    String(vu.state["baseUrl"] ?? "") + "/account/orders",
                  "sec-fetch-dest": "image",
                  "sec-fetch-mode": "no-cors",
                  "sec-fetch-site": "same-origin",
                },
              },
            );
          },
          async () => {
            await vu.request(
              "GET",
              "/assets/products/sonic-elektrische-tandenborstel-1.svg",
              {
                headers: {
                  accept:
                    "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                  priority: "i",
                  referer:
                    String(vu.state["baseUrl"] ?? "") + "/account/orders",
                  "sec-fetch-dest": "image",
                  "sec-fetch-mode": "no-cors",
                  "sec-fetch-site": "same-origin",
                },
              },
            );
          },
          async () => {
            await vu.request(
              "GET",
              "/assets/products/noma-pannenset-4-delig-1.svg",
              {
                headers: {
                  accept:
                    "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8",
                  priority: "i",
                  referer:
                    String(vu.state["baseUrl"] ?? "") + "/account/orders",
                  "sec-fetch-dest": "image",
                  "sec-fetch-mode": "no-cors",
                  "sec-fetch-site": "same-origin",
                },
              },
            );
          },
        ],
        { concurrency: 100 },
      );
    });
    await vu.transaction("11_ViewOrder", async () => {
      await vu.sleep({ random: { min: "2500ms", max: "7500ms" } });
      await vu.request(
        "GET",
        "/account/orders/" + String(vu.state["orderNumber"] ?? ""),
        {
          name: "/account/orders/{orderNumber}",
          headers: {
            accept:
              "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
            priority: "u=0, i",
            referer: String(vu.state["baseUrl"] ?? "") + "/account/orders",
            "sec-fetch-dest": "document",
            "sec-fetch-mode": "navigate",
            "sec-fetch-site": "same-origin",
            "sec-fetch-user": "?1",
            "upgrade-insecure-requests": "1",
          },
        },
      );
      await vu.parallel(
        [
          async () => {
            await vu.request("GET", "/api/config", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") +
                  "/account/orders/" +
                  String(vu.state["orderNumber"] ?? ""),
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/navigation", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") +
                  "/account/orders/" +
                  String(vu.state["orderNumber"] ?? ""),
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/session", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") +
                  "/account/orders/" +
                  String(vu.state["orderNumber"] ?? ""),
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
          async () => {
            await vu.request("GET", "/api/csrf", {
              headers: {
                accept: "*/*",
                "content-type": "application/json",
                priority: "u=1, i",
                referer:
                  String(vu.state["baseUrl"] ?? "") +
                  "/account/orders/" +
                  String(vu.state["orderNumber"] ?? ""),
                "sec-fetch-dest": "empty",
                "sec-fetch-mode": "cors",
                "sec-fetch-site": "same-origin",
              },
            });
          },
        ],
        { concurrency: 100 },
      );
      await vu.request(
        "GET",
        "/api/account/orders/" + String(vu.state["orderNumber"] ?? ""),
        {
          name: "/api/account/orders/{orderNumber}",
          headers: {
            accept: "*/*",
            "content-type": "application/json",
            priority: "u=1, i",
            referer:
              String(vu.state["baseUrl"] ?? "") +
              "/account/orders/" +
              String(vu.state["orderNumber"] ?? ""),
            "sec-fetch-dest": "empty",
            "sec-fetch-mode": "cors",
            "sec-fetch-site": "same-origin",
          },
          check: [{ contains: '"statusLabel":"Order is being processed"' }],
        },
      );
    });
  },
);
