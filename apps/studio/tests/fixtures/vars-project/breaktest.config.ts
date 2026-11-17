import { defineProject, csv } from "breaktest";
import { shop } from "./flows/shop.ts";

export const users = csv("data/users.csv", { variables: ["login", "password"] });

export default defineProject({
    profiles: {
        local: {
            default: true,
            variables: { thinkMin: "1s", thinkMax: 3, recorded: "5s", note: "a */ b" },
            files: [{ file: "data/items.csv", variables: ["sku", "login"] }],
        },
    },
    tests: { smoke: { duration: "10s", flows: [{ flow: shop, users: 1 }] } },
});
