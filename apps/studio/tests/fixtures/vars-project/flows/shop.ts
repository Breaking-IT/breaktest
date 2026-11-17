import { flow } from "breaktest";

export const shop = flow({ name: "Shop" }, async (vu) => {
    await vu.get("/api/csrf", { extract: { csrf: { regex: "token=(\\w+)" }, ids: { jsonpath: "$.ids[*]", which: "all" } } });
    await vu.post(`/api/orders/${vu.vars.csrf}`, { extract: { "orderId": { jsonpath: "$.id" }, ids: { jsonpath: "$.other" } } });
    await vu.request("put", "/api/basket", { extract: { basketType: { regex: "basketType=(\\w+)", match: "all" } } });
    vu.vars.cursor = "0";
    vu.vars["page"] = "1";
    vu.vars.csrf = "again";
});
