import { csv, flow } from "breaktest";
import { apiHeaders, home } from "./home";
import { generateIban } from "./iban";

const customers = csv<{ email: string; firstName: string }>(
  "data/customers.csv",
);

export default flow({ name: "Purchase", onError: "continue" }, async (vu) => {
  const customer = customers.next(vu);
  await home(vu);
  await vu.transaction("Checkout", async () => {
    const paid = await vu.post("/api/checkout", {
      name: "Pay",
      headers: { ...apiHeaders, "Content-Type": "application/json" },
      json: {
        email: customer.email,
        name: customer.firstName,
        iban: generateIban(),
      },
      extract: { orderId: { jsonpath: "$.id" } },
      check: [{ status: [200, 201] }, { maxDuration: "2s" }],
    });
    await vu.get(`/api/orders/${paid.extracted.orderId ?? ""}`, {
      name: "Order status",
      headers: apiHeaders,
      check: { jsonpath: "$.status", equals: "paid" },
    });
  });
});
