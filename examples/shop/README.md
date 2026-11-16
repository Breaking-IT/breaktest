# Shop project

`breaktest.config.ts` is the TypeScript entry point. It imports browsing, checkout, a shared
homepage transaction and the IBAN generator. The CSV source retains native allocation and
EOF behavior; request checks and extraction run in Rust. Requests that only need native
checks do not read a response in JavaScript.

```sh
bt check examples/shop --typecheck
bt studio examples/shop
bt validate examples/shop --test smoke
```

Set the profile URLs to a service you own before validation or load testing. This is a
structural example; its checkout schema and IBAN helper are not a ready-made client for
every example server. The smoke test runs each flow once. The load test preserves the
closed browsing workload and open checkout workload from `breaktest.yaml`.

The YAML files remain the reference during migration. To run them explicitly, use
`bt validate examples/shop/breaktest.yaml --test smoke`. Directory resolution now picks
the TypeScript config when both exist.

The uniform browse delay spans 1–3 seconds and uses the native per-user seeded stream
through `vu.sleep({ random: { min: "1s", max: "3s" } })`. The IBAN script already used
JavaScript `Math.random()` in the YAML plan and retains that unseeded behavior. Missing extraction values and native checks retain the flow's error policy;
checkout uses `onError: "continue"` as the YAML reference does.
