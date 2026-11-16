# Uploads

The TypeScript counterpart preserves the multipart upload, request names, checks, empty
query/header values and ISO-8859-1 encoding of `uploads.yaml`.

```sh
cargo run --release -p bt-engine --example shop_server
bt check examples/uploads --typecheck
bt validate examples/uploads
bt run examples/uploads --test once
```

`people.csv` is a project-relative asset and is declared explicitly for packing. Neither
request reads a JavaScript response body: multipart construction, encoding and response
checks stay native. Use `uploads.yaml` explicitly to run the retained YAML reference.
