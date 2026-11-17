import { flow } from "breaktest";
import { apiHeaders, home } from "./home";

export default flow({ name: "Browse" }, async (vu) => {
  const categorySlug = await home(vu);
  // Same uniform interval as the YAML example, but not driven by the native plan seed.
  await vu.sleep({ random: { min: "1s", max: "3s" } });
  for (let i = 0; i < 2; i++) {
    await vu.get("/api/products", {
      headers: apiHeaders,
      query: { category: categorySlug ?? "" },
      check: { status: 200 },
    });
  }
});
