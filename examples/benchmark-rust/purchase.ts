import { flow } from "breaktest";

export default flow({ name: "Synthetic purchase" }, async (vu) => {
  let marker = "";

  for (let page = 1; page <= 10; page++) {
    await vu.transaction(`Fixture page ${page}`, async () => {
      const path = `/fixture/pages/${page}`;
      const response = await vu.get(path, {
        check: { status: 200 },
        extract: { marker: { regex: "(x{8})" } },
      });
      marker = response.extracted.marker ?? "";

      const assets = (first: number, count: number) =>
        Array.from({ length: count }, (_, offset) =>
          () => vu.get(`${path}/assets/${first + offset}`),
        );
      await vu.parallel(assets(1, 6), { concurrency: 6 });
      await vu.parallel(assets(7, 2), { concurrency: 100 });
    });
  }

  await vu.transaction("Submit fixture", async () => {
    await vu.post("/fixture/orders", {
      headers: { "X-Fixture-Marker": marker },
      json: { item: "fixture-widget", quantity: 1, reference: "synthetic-order-001" },
      check: [{ status: 200 }, { contains: marker }],
    });
    for (let item = 1; item <= 6; item++) {
      await vu.get(`/fixture/orders/synthetic-order-001/items/${item}`, {
        query: { marker },
        check: { status: 200 },
      });
    }
  });
});
