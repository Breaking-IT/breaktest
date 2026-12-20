//! An OpenAPI or Swagger JSON document becomes request functions in a TypeScript project.

use serde_json::json;
use std::fs;

fn shop() -> serde_json::Value {
    json!({
        "openapi": "3.0.3",
        "info": {"title": "Shop API", "version": "1"},
        "servers": [{"url": "https://{env}.shop.example/v2", "variables": {"env": {"default": "api"}}}],
        "paths": {
            "/pets": {
                "get": {
                    "tags": ["pets"],
                    "operationId": "listPets",
                    "summary": "List the pets",
                    "parameters": [
                        {"name": "limit", "in": "query", "schema": {"type": "integer", "minimum": 1, "maximum": 50}},
                        {"name": "tags", "in": "query", "example": ["dog", "cat"], "schema": {"type": "array", "items": {"type": "string"}}},
                        {"name": "X-Trace", "in": "header", "example": "abc"},
                        {"name": "Accept", "in": "header", "schema": {"type": "string"}}
                    ],
                    "responses": {"200": {"content": {"application/json": {}}}}
                },
                "post": {
                    "tags": ["pets"],
                    "operationId": "createPet",
                    "requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Pet"}}}},
                    "responses": {"201": {"description": "made"}}
                }
            },
            "/pets/{petId}": {
                "parameters": [{"name": "petId", "in": "path", "required": true, "schema": {"type": "integer", "format": "int64"}}],
                "get": {"tags": ["pets"], "responses": {"200": {"content": {"application/json": {}, "application/xml": {}}}}},
                "delete": {"tags": ["pets"], "operationId": "delete-pet", "responses": {"204": {"description": "gone"}}}
            },
            "/pets/{petId}/photo": {
                "post": {
                    "tags": ["pets"],
                    "operationId": "uploadPhoto",
                    "parameters": [{"name": "petId", "in": "path", "required": true, "schema": {"type": "integer", "format": "int64"}}],
                    "requestBody": {"content": {"multipart/form-data": {"schema": {"type": "object", "properties": {
                        "caption": {"type": "string", "example": "Rex at the beach"},
                        "photo": {"type": "string", "format": "binary"}
                    }}}}},
                    "responses": {"200": {"description": "ok"}}
                }
            },
            "/orders": {
                "post": {
                    "summary": "Place an order",
                    "requestBody": {"content": {"application/x-www-form-urlencoded": {"schema": {"type": "object", "properties": {
                        "petId": {"type": "integer", "format": "int64"},
                        "quantity": {"type": "integer", "default": 1}
                    }}}}},
                    "responses": {"200": {"description": "ok"}}
                }
            },
            "/orders/export": {
                "put": {
                    "requestBody": {"content": {"application/octet-stream": {"schema": {"type": "string", "format": "binary"}}}},
                    "responses": {"200": {"description": "ok"}}
                }
            }
        },
        "components": {"schemas": {
            "Pet": {"type": "object", "properties": {
                "id": {"type": "integer", "readOnly": true},
                "name": {"type": "string", "example": "Rex"},
                "status": {"type": "string", "enum": ["available", "sold"]},
                "owner": {"$ref": "#/components/schemas/Owner"},
                "friends": {"type": "array", "items": {"$ref": "#/components/schemas/Pet"}}
            }},
            "Owner": {"allOf": [{"type": "object", "properties": {"email": {"type": "string", "format": "email"}}}], "properties": {"vip": {"type": "boolean"}}}
        }}
    })
}

#[test]
fn an_openapi_document_becomes_a_project_of_request_functions() {
    let dir = bt_test_support::TestDir::new("openapi-new");
    let source = dir.join("shop-api.json");
    fs::write(&source, shop().to_string()).unwrap();
    let out = dir.join("shop");
    let imported = bt_import::openapi::project::import(&source, &out).unwrap();

    assert_eq!(imported.functions, 7);
    assert_eq!(
        imported.modules,
        ["api/shop-api/pets.ts", "api/shop-api/orders.ts"]
    );
    let config = fs::read_to_string(out.join("breaktest.config.ts")).unwrap();
    assert!(config.contains("name: \"Shop API\""), "{config}");
    assert!(
        config.contains("baseUrl: \"https://api.shop.example\""),
        "{config}"
    );
    assert!(
        config.contains("import \"./api/shop-api/pets\";\nimport \"./api/shop-api/orders\";\n"),
        "{config}"
    );

    let pets = fs::read_to_string(out.join("api/shop-api/pets.ts")).unwrap();
    assert!(pets.starts_with("// pets: 5 requests imported from shop-api.json, with sample values.\nimport { type VU } from \"breaktest\";\n"), "{pets}");
    // A list sent as repeated parameters keeps the query in the path; `Accept` comes from
    // the responses, not the parameter.
    assert!(
        pets.contains(
            "/** GET /pets: List the pets */\nexport async function listPets(vu: VU) {\n"
        ),
        "{pets}"
    );
    assert!(pets.contains("await vu.get(\"/v2/pets?limit="), "{pets}");
    assert!(pets.contains("&tags=dog&tags=cat\", {"), "{pets}");
    assert!(pets.contains("name: \"GET /pets\""), "{pets}");
    assert!(pets.contains("\"x-trace\": \"abc\""), "{pets}");
    assert!(pets.contains("\"accept\": \"application/json\""), "{pets}");
    // A body from the schema: examples and enums first, read-only fields left out, and a
    // schema that contains itself ends.
    assert!(
        pets.contains(
            "export async function createPet(vu: VU) {\n    await vu.post(\"/v2/pets\", {"
        ),
        "{pets}"
    );
    assert!(pets.contains("name: \"Rex\""), "{pets}");
    assert!(pets.contains("status: \"available\""), "{pets}");
    assert!(pets.contains("@example.com\""), "{pets}");
    assert!(pets.contains("vip: true"), "{pets}");
    assert!(pets.contains("friends: [null]"), "{pets}");
    assert!(!pets.contains("id:"), "{pets}");
    // No operationId: the method and path name the function; the path's parameter is shared.
    assert!(
        pets.contains("/** GET /pets/{petId} */\nexport async function getPetsPetId(vu: VU) {"),
        "{pets}"
    );
    assert!(
        pets.contains("\"accept\": \"application/json, application/xml\""),
        "{pets}"
    );
    assert!(
        pets.contains("export async function deletePet(vu: VU) {\n    await vu.delete(\"/v2/pets/"),
        "{pets}"
    );
    // A file field cannot be sampled: the rest of the form is there and the file is to do.
    assert!(pets.contains("// TODO(bt import): add the file for photo to the multipart body's `files`\nexport async function uploadPhoto(vu: VU) {"), "{pets}");
    assert!(
        pets.contains("multipart: { fields: { caption: \"Rex at the beach\" } }"),
        "{pets}"
    );

    // Without a tag, the first path segment groups the operations.
    let orders = fs::read_to_string(out.join("api/shop-api/orders.ts")).unwrap();
    assert!(
        orders.contains(
            "/** POST /orders: Place an order */\nexport async function postOrders(vu: VU) {"
        ),
        "{orders}"
    );
    assert!(orders.contains("quantity: \"1\""), "{orders}");
    assert!(orders.contains("// TODO(bt import): add the application/octet-stream request body\nexport async function putOrdersExport(vu: VU) {"), "{orders}");
    assert!(
        orders.contains("\"content-type\": \"application/octet-stream\""),
        "{orders}"
    );
    // The same field has the same sample in every request.
    let id = |text: &str, before: &str| {
        let at = text.find(before).unwrap() + before.len();
        text[at..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
    };
    assert_eq!(id(&pets, "vu.delete(\"/v2/pets/"), id(&orders, "petId: \""));
    assert!(
        imported.notes.iter().any(|n| n.contains(
            "PUT /orders/export (`putOrdersExport`): add the application/octet-stream request body"
        )),
        "{:?}",
        imported.notes
    );

    // The project reads, with its starter flow and the functions.
    bt_plan::typescript::prepare(&out.join("breaktest.config.ts")).unwrap();
    assert!(out.join("flows/main.ts").exists());
}

#[test]
fn a_document_is_added_to_an_open_project_beside_what_it_has() {
    let dir = bt_test_support::TestDir::new("openapi-into");
    let source = dir.join("shop-api.json");
    fs::write(&source, shop().to_string()).unwrap();
    let config = bt_codegen::starter::create(&dir, "mine").unwrap();
    let before = fs::read_to_string(&config).unwrap();

    let first = bt_import::openapi::project::import_into(&source, &config).unwrap();
    assert_eq!(
        first.modules,
        ["api/shop-api/pets.ts", "api/shop-api/orders.ts"]
    );
    let after = fs::read_to_string(&config).unwrap();
    // Only the imports are added: the profile keeps its address.
    assert_eq!(
        after.replace(
            "import \"./api/shop-api/pets\";\nimport \"./api/shop-api/orders\";\n",
            ""
        ),
        before
    );
    assert!(
        first
            .notes
            .iter()
            .any(|n| n.contains("Base URL not changed: the API is at https://api.shop.example")),
        "{:?}",
        first.notes
    );

    // A second import of the same document stands beside the first.
    let second = bt_import::openapi::project::import_into(&source, &config).unwrap();
    assert_eq!(
        second.modules,
        ["api/shop-api-2/pets.ts", "api/shop-api-2/orders.ts"]
    );
    bt_plan::typescript::prepare(&config).unwrap();
}

#[test]
fn swagger_2_parameters_bodies_and_base_path_are_read() {
    let document = json!({
        "swagger": "2.0",
        "info": {"title": "Old shop"},
        "host": "old.shop.example",
        "basePath": "/api/",
        "schemes": ["http"],
        "consumes": ["application/json"],
        "produces": ["application/json"],
        "paths": {"/items/{id}": {"put": {
            "operationId": "updateItem",
            "parameters": [
                {"name": "id", "in": "path", "required": true, "type": "string", "format": "uuid"},
                {"name": "fields", "in": "query", "type": "array", "items": {"type": "string"}, "collectionFormat": "pipes", "default": ["a", "b"]},
                {"name": "body", "in": "body", "schema": {"type": "object", "properties": {"price": {"type": "number", "minimum": 0, "maximum": 10}}}}
            ],
            "responses": {"200": {"description": "ok"}}
        }}}
    });
    let converted = bt_import::openapi::convert(&document.to_string(), "old.json").unwrap();
    assert_eq!(converted.server.as_deref(), Some("http://old.shop.example"));
    assert_eq!(converted.groups.len(), 1);
    assert_eq!(converted.groups[0].name, "items");
    let request = &converted.groups[0].operations[0].request;
    let path = request["path"].as_str().unwrap();
    assert!(path.starts_with("/api/items/"), "{path}");
    assert_eq!(path.len(), "/api/items/".len() + 36, "{path}");
    assert_eq!(request["query"], json!({"fields": "a|b"}));
    let price = request["body"]["json"]["price"].as_f64().unwrap();
    assert!((0.0..=10.0).contains(&price), "{price}");
    assert_eq!(request["headers"]["Accept"], "application/json");
    assert_eq!(request["method"], "PUT");
}

#[test]
fn what_is_not_an_openapi_json_document_is_refused_with_the_reason() {
    let yaml = bt_import::openapi::convert("openapi: 3.0.0\npaths: {}\n", "api.yaml").unwrap_err();
    assert!(
        yaml.contains("api.yaml is not JSON") && yaml.contains("YAML"),
        "{yaml}"
    );
    let other = bt_import::openapi::convert("{\"log\": {}}", "x.json").unwrap_err();
    assert_eq!(
        other,
        "x.json is not an OpenAPI 3.x or Swagger 2.0 JSON document with paths"
    );
    let empty = bt_import::openapi::convert("{\"openapi\": \"3.1.0\", \"paths\": {}}", "x.json")
        .unwrap_err();
    assert_eq!(empty, "x.json contains no HTTP operations");
    let dangling = json!({"openapi": "3.0.0", "paths": {"/a": {"get": {"parameters": [{"$ref": "#/components/parameters/missing"}]}}}});
    let dangling = bt_import::openapi::convert(&dangling.to_string(), "x.json").unwrap_err();
    assert_eq!(
        dangling,
        "GET /a: unresolved reference #/components/parameters/missing"
    );
}

/// The request of the one operation `document` has.
fn only(document: serde_json::Value) -> bt_import::openapi::Operation {
    let converted = bt_import::openapi::convert(&document.to_string(), "api.json").unwrap();
    converted.groups[0].operations[0].clone()
}

fn with(operation: serde_json::Value, schemas: serde_json::Value) -> serde_json::Value {
    json!({"openapi": "3.1.0", "paths": {"/things/{id}": {"patch": operation}}, "components": {"schemas": schemas}})
}

fn json_body(
    schema: serde_json::Value,
    example: Option<serde_json::Value>,
    schemas: serde_json::Value,
) -> serde_json::Value {
    let mut media = json!({"schema": schema});
    if let Some(example) = example {
        media["example"] = example;
    }
    let op = only(with(
        json!({"requestBody": {"content": {"application/json": media}}}),
        schemas,
    ));
    op.request["body"]["json"].clone()
}

#[test]
fn a_sample_follows_what_the_document_gives_and_the_schema_asks() {
    // An example of the whole object keeps its fields: nothing is added to what it updates.
    let user = json!({"type": "object", "properties": {"displayName": {"type": "string"}, "email": {"type": "string"}, "id": {"type": "string", "readOnly": true}}});
    assert_eq!(
        json_body(
            user.clone(),
            Some(json!({"displayName": "Anna", "id": "7"})),
            json!({})
        ),
        json!({"displayName": "Anna"})
    );
    assert_eq!(
        json_body(user, None, json!({})).as_object().unwrap().len(),
        2
    );
    // What a schema says beside its alternatives holds with the one sampled.
    let either = json!({"properties": {"kind": {"type": "string", "enum": ["card"]}}, "oneOf": [{"properties": {"number": {"type": "string", "example": "4111"}}}, {"properties": {"iban": {"type": "string"}}}]});
    assert_eq!(
        json_body(either, None, json!({})),
        json!({"number": "4111", "kind": "card"})
    );
    // OpenAPI 3.1: a default beside a `$ref` is this use's value, and `readOnly` there counts.
    let referring = json!({"type": "object", "properties": {
        "currency": {"$ref": "#/components/schemas/Code", "default": "EUR"},
        "made": {"$ref": "#/components/schemas/Code", "readOnly": true}
    }});
    assert_eq!(
        json_body(referring, None, json!({"Code": {"type": "string"}})),
        json!({"currency": "EUR"})
    );
    // A list has as many items as it must at least, and none when it may have none.
    let lists = json!({"type": "object", "properties": {
        "point": {"type": "array", "minItems": 2, "maxItems": 2, "items": {"type": "number", "example": 1.5}},
        "none": {"type": "array", "maxItems": 0, "items": {"type": "string"}}
    }});
    assert_eq!(
        json_body(lists, None, json!({})),
        json!({"point": [1.5, 1.5], "none": []})
    );
}

#[test]
fn a_schema_that_expands_without_end_is_cut_short_and_said_so() {
    // Twelve levels, each with four properties of the next: 16 million values, no cycle.
    let mut schemas = serde_json::Map::new();
    for level in 0..12 {
        let next = json!({"$ref": format!("#/components/schemas/L{}", level + 1)});
        schemas.insert(
            format!("L{level}"),
            json!({"type": "object", "properties": {"a": next, "b": next, "c": next, "d": next}}),
        );
    }
    schemas.insert("L12".into(), json!({"type": "string"}));
    let started = std::time::Instant::now();
    let op = only(with(
        json!({"requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/L0"}}}}}),
        schemas.into(),
    ));
    assert!(started.elapsed().as_secs() < 5);
    assert!(
        op.todo.iter().any(|todo| todo.contains("cut short")),
        "{:?}",
        op.todo
    );
    assert!(op.request["body"]["json"].to_string().len() < 2_000_000);
}

#[test]
fn requests_are_written_as_the_document_serializes_them() {
    // Path parameters by style; the values are encoded, the delimiters are not.
    let matrix = only(
        json!({"openapi": "3.0.0", "paths": {"/pets/{id}/{tags}{point}": {"get": {"parameters": [
            {"name": "id", "in": "path", "style": "matrix", "example": "4 2"},
            {"name": "tags", "in": "path", "style": "label", "explode": true, "example": ["a", "b"]},
            {"name": "point", "in": "path", "style": "matrix", "explode": true, "example": {"x": 1, "y": 2}}
        ]}}}}),
    );
    assert_eq!(matrix.request["path"], "/pets/;id=4%202/.a.b;x=1;y=2");

    // An operation's own server is said in full; the others keep the profile's address.
    let servers = bt_import::openapi::convert(
        &json!({"openapi": "3.0.0", "servers": [{"url": "https://api.example/v1"}], "paths": {
            "/a": {"get": {}},
            "/upload": {"post": {"servers": [{"url": "https://files.example/v2/"}]}},
            "/same": {"get": {"servers": [{"url": "https://api.example/other"}]}}
        }})
        .to_string(),
        "api.json",
    )
    .unwrap();
    let requests: Vec<_> = servers.operations().map(|op| op.request.clone()).collect();
    assert_eq!(requests[0]["path"], "/v1/a");
    assert_eq!(requests[1]["url"], "https://files.example/v2/upload");
    assert!(requests[1].get("path").is_none());
    assert_eq!(requests[2]["path"], "/other/same");

    // A Swagger body in a media type a sample cannot be written in is left to do.
    let xml = only(
        json!({"swagger": "2.0", "consumes": ["application/xml"], "paths": {"/a": {"post": {"parameters": [
            {"name": "body", "in": "body", "schema": {"type": "object", "properties": {"a": {"type": "string"}}}}
        ]}}}}),
    );
    assert!(xml.request.get("body").is_none(), "{}", xml.request);
    assert_eq!(xml.request["headers"]["Content-Type"], "application/xml");
    assert_eq!(xml.todo, ["add the application/xml request body"]);

    // A structured part of a multipart body is JSON, as OpenAPI sends it by default.
    let multipart = only(
        json!({"openapi": "3.0.0", "paths": {"/a": {"post": {"requestBody": {"content": {"multipart/form-data": {"schema": {"type": "object", "properties": {
            "metadata": {"type": "object", "properties": {"title": {"type": "string", "example": "x"}}},
            "note": {"type": "string", "example": "plain"}
        }}}}}}}}}),
    );
    assert_eq!(
        multipart.request["body"]["multipart"]["fields"],
        json!({"metadata": "{\"title\":\"x\"}", "note": "plain"})
    );
}

#[test]
fn the_documents_texts_cannot_become_code_or_variables() {
    let dir = bt_test_support::TestDir::new("openapi-texts");
    let document = json!({"openapi": "3.0.0", "info": {"title": "T"}, "paths": {
        "/a*/{id}": {"post": {
            "tags": ["evil\nconsole.log('ran'); //"],
            "operationId": "public",
            "summary": "ends */ console.log('ran'); /* and\u{2028}console.log('ran')",
            "parameters": [
                {"name": "id", "in": "path", "example": "$5"},
                {"name": "q", "in": "query", "example": "${secret}"},
                {"name": "X-Price", "in": "header", "example": "$$ ${x}"}
            ],
            "requestBody": {"content": {"application/json": {"example": {"text": "${name} costs $5", "${key}": 1}}}}
        }},
        "/b": {"get": {"operationId": "interface"}}
    }});
    let source = dir.join("a\u{2028}console.log('ran'); name.json");
    fs::write(&source, document.to_string()).unwrap();
    let out = dir.join("out");
    let imported = bt_import::openapi::project::import(&source, &out).unwrap();
    // The project reads: no reserved word names a function, no comment ends early.
    bt_plan::typescript::prepare(&out.join("breaktest.config.ts")).unwrap();
    let mut code = String::new();
    for module in &imported.modules {
        code.push_str(&fs::read_to_string(out.join(module)).unwrap());
    }
    for line in code.lines().filter(|line| line.contains("console.log")) {
        assert!(
            line.starts_with("//")
                || line.starts_with("/**")
                    && line.ends_with("*/")
                    && line.matches("*/").count() == 1,
            "{line}"
        );
    }
    assert!(
        !code.contains("function public(") && !code.contains("function interface("),
        "{code}"
    );
    // Dollar signs are the document's own text, not variables of the virtual user.
    assert!(!code.contains("vu.vars"), "{code}");
    assert!(code.contains("\"${name} costs $5\""), "{code}");
    assert!(code.contains("\"${key}\": 1"), "{code}");
    assert!(code.contains("q: \"${secret}\""), "{code}");
    assert!(code.contains("\"x-price\": \"$$ ${x}\""), "{code}");
    assert!(code.contains("/a*/%245\""), "{code}");
}

#[test]
fn a_new_project_folder_is_claimed_before_anything_is_written() {
    let dir = bt_test_support::TestDir::new("openapi-claim");
    let source = dir.join("api.json");
    fs::write(&source, shop().to_string()).unwrap();
    // A folder that is there, even empty, is another's: nothing is written into or removed.
    let out = dir.join("taken");
    fs::create_dir(&out).unwrap();
    let error = bt_import::openapi::project::import(&source, &out).unwrap_err();
    assert!(
        error.to_string().contains("exists; give a new folder"),
        "{error}"
    );
    assert!(out.exists() && fs::read_dir(&out).unwrap().next().is_none());
    // Into an open project: no staged copy of the configuration is left behind.
    let config = bt_codegen::starter::create(&dir, "mine").unwrap();
    bt_import::openapi::project::import_into(&source, &config).unwrap();
    let left: Vec<_> = fs::read_dir(config.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn the_edges_of_sampling_and_serializing_hold() {
    // An example on the chosen alternative is complete too: nothing is added beside it.
    let either = json!({"properties": {"note": {"type": "string"}}, "oneOf": [{"$ref": "#/components/schemas/Named"}]});
    let named = json!({"Named": {"type": "object", "example": {"name": "Ada"}, "properties": {"name": {"type": "string"}}}});
    assert_eq!(json_body(either, None, named), json!({"name": "Ada"}));
    // A default beside the body's own `$ref` is the body.
    assert_eq!(
        json_body(
            json!({"$ref": "#/components/schemas/Code", "default": "EUR"}),
            None,
            json!({"Code": {"type": "string"}})
        ),
        json!("EUR")
    );
    // A read-only field of an example stays out when an `allOf` part says so.
    let parts = json!({"allOf": [{"properties": {"id": {"type": "integer", "readOnly": true}}}]});
    assert_eq!(
        json_body(parts, Some(json!({"id": 7, "name": "Ada"})), json!({})),
        json!({"name": "Ada"})
    );
    // Items that must differ are sampled apart; a pair of booleans cannot be, and is said.
    let unique = json!({"type": "object", "properties": {
        "codes": {"type": "array", "minItems": 3, "uniqueItems": true, "items": {"type": "string"}}
    }});
    let codes = json_body(unique, None, json!({}))["codes"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(codes.len(), 3);
    assert!(
        codes[0] != codes[1] && codes[1] != codes[2] && codes[0] != codes[2],
        "{codes:?}"
    );
    let flags = only(with(
        json!({"requestBody": {"content": {"application/json": {"schema":
        {"type": "array", "minItems": 2, "uniqueItems": true, "items": {"type": "boolean"}}}}}}),
        json!({}),
    ));
    assert_eq!(
        flags.todo,
        ["the items of `body` must differ: change the repeated ones"]
    );
    // More items than a sample holds are said, not silently left out.
    let many = only(with(
        json!({"requestBody": {"content": {"application/json": {"schema":
        {"type": "array", "minItems": 21, "items": {"type": "integer"}}}}}}),
        json!({}),
    ));
    assert_eq!(many.request["body"]["json"].as_array().unwrap().len(), 20);
    assert_eq!(
        many.todo,
        ["`body` needs 21 items and has 20: add the rest"]
    );
    // Lists in lists count every item: the sample ends at its limit.
    let mut nested = json!({"type": "string"});
    for _ in 0..6 {
        nested = json!({"type": "array", "minItems": 20, "items": nested});
    }
    let nested = only(with(
        json!({"requestBody": {"content": {"application/json": {"schema": nested}}}}),
        json!({}),
    ));
    assert!(
        nested.todo.iter().any(|todo| todo.contains("cut short")),
        "{:?}",
        nested.todo
    );
    assert!(nested.request["body"]["json"].to_string().len() < 2_000_000);
    // One value is its own range.
    assert_eq!(
        json_body(
            json!({"type": "number", "minimum": 0.0001, "maximum": 0.0001}),
            None,
            json!({})
        ),
        json!(0.0001)
    );

    // The body the importer can write is chosen over one it cannot.
    let chosen = only(
        json!({"openapi": "3.0.0", "paths": {"/a": {"post": {"requestBody": {"content": {
            "application/xml": {"schema": {"type": "object"}},
            "application/x-www-form-urlencoded": {"schema": {"type": "object", "properties": {"a": {"type": "string", "example": "1"}}}}
        }}}}}}),
    );
    assert_eq!(chosen.request["body"], json!({"form": {"a": "1"}}));
    assert!(chosen.todo.is_empty());
    // An object is not XML, whatever the type is called.
    for document in [
        json!({"swagger": "2.0", "consumes": ["text/xml"], "paths": {"/a": {"post": {"parameters": [{"name": "body", "in": "body", "schema": {"type": "object", "properties": {"a": {"type": "string"}}}}]}}}}),
        json!({"openapi": "3.0.0", "paths": {"/a": {"post": {"requestBody": {"content": {"text/xml": {"schema": {"type": "object", "properties": {"a": {"type": "string"}}}}}}}}}}),
    ] {
        let xml = only(document);
        assert!(xml.request.get("body").is_none(), "{}", xml.request);
        assert_eq!(xml.todo, ["add the text/xml request body"]);
    }
    // A text body that is a text is written.
    let plain = only(
        json!({"openapi": "3.0.0", "paths": {"/a": {"post": {"requestBody": {"content": {"text/plain": {"schema": {"type": "string", "example": "hello"}}}}}}}}),
    );
    assert_eq!(plain.request["body"], "hello");
    // A structured multipart field is JSON text, and said to be checked.
    let multipart = only(
        json!({"openapi": "3.0.0", "paths": {"/a": {"post": {"requestBody": {"content": {"multipart/form-data": {"schema": {"type": "object", "properties": {
            "tags": {"type": "array", "example": ["a", "b"], "items": {"type": "string"}}
        }}}}}}}}}),
    );
    assert_eq!(
        multipart.request["body"]["multipart"]["fields"],
        json!({"tags": "[\"a\",\"b\"]"})
    );
    assert_eq!(multipart.todo.len(), 1);

    // Headers and matrix parameters as RFC 6570 writes them.
    let styles = only(
        json!({"openapi": "3.0.0", "paths": {"/a{empty}": {"get": {"parameters": [
            {"name": "empty", "in": "path", "style": "matrix", "example": ""},
            {"name": "X-Point", "in": "header", "explode": true, "example": {"x": 1, "y": 2}},
            {"name": "X-Flat", "in": "header", "example": {"x": 1, "y": 2}}
        ]}}}}),
    );
    assert_eq!(styles.request["path"], "/a;empty");
    assert_eq!(styles.request["headers"]["X-Point"], "x=1,y=2");
    assert_eq!(styles.request["headers"]["X-Flat"], "x,1,y,2");

    // A server given without its scheme still names a host; Swagger's own schemes count.
    let network = bt_import::openapi::convert(
        &json!({"openapi": "3.0.0", "servers": [{"url": "https://api.example"}], "paths": {
            "/upload": {"post": {"servers": [{"url": "//files.example/v2"}]}}
        }})
        .to_string(),
        "api.json",
    )
    .unwrap();
    assert_eq!(
        network.groups[0].operations[0].request["url"],
        "https://files.example/v2/upload"
    );
    let secure = bt_import::openapi::convert(
        &json!({"swagger": "2.0", "host": "api.example", "schemes": ["http"], "paths": {
            "/login": {"post": {"schemes": ["https"]}},
            "/news": {"get": {}}
        }})
        .to_string(),
        "api.json",
    )
    .unwrap();
    assert_eq!(secure.server.as_deref(), Some("http://api.example"));
    let requests: Vec<_> = secure.operations().map(|op| op.request.clone()).collect();
    assert_eq!(requests[0]["url"], "https://api.example/login");
    assert_eq!(requests[1]["path"], "/news");
}

#[test]
fn the_documents_texts_stay_where_they_are_written() {
    let dir = bt_test_support::TestDir::new("openapi-places");
    // A project named like the starter's address; a summary whose control character hides
    // the end of a comment; a sample that reads like the next function's first line.
    let document = json!({"openapi": "3.0.0", "info": {"title": "http://localhost"}, "servers": [{"url": "https://shop.example"}], "paths": {
        "/a": {"post": {"tags": ["t"], "operationId": "alpha", "summary": "ends *\u{1}/ console.log('ran'); /*",
            "requestBody": {"content": {"application/json": {"example": "export async function beta(vu: VU)"}}}}},
        "/b": {"get": {"tags": ["t"], "operationId": "beta", "summary": "The second"}}
    }});
    let source = dir.join("api.json");
    fs::write(&source, document.to_string()).unwrap();
    let out = dir.join("out");
    bt_import::openapi::project::import(&source, &out).unwrap();
    bt_plan::typescript::prepare(&out.join("breaktest.config.ts")).unwrap();
    let config = fs::read_to_string(out.join("breaktest.config.ts")).unwrap();
    assert!(config.contains("name: \"http://localhost\""), "{config}");
    assert!(
        config.contains("baseUrl: \"https://shop.example\""),
        "{config}"
    );
    let code = fs::read_to_string(out.join("api/api/t.ts")).unwrap();
    assert!(
        code.contains(
            "/** POST /a: ends * / console.log('ran'); /* */\nexport async function alpha(vu: VU) {"
        ),
        "{code}"
    );
    assert!(
        code.contains("json: \"export async function beta(vu: VU)\""),
        "{code}"
    );
    assert!(
        code.contains("/** GET /b: The second */\nexport async function beta(vu: VU) {"),
        "{code}"
    );
}

#[test]
fn what_the_third_review_found_holds() {
    // A server's query stays where the operation's path is appended to it.
    let gateway = only(
        json!({"openapi": "3.0.0", "servers": [{"url": "https://api.example/gateway?route="}], "paths": {"/pets": {"get": {}}}}),
    );
    assert_eq!(gateway.request["path"], "/gateway?route=/pets");
    // An example beside the alternative's `$ref` is complete as well.
    let either = json!({"properties": {"note": {"type": "string"}}, "oneOf": [{"$ref": "#/components/schemas/User", "example": {"name": "Ada"}}]});
    let user = json!({"User": {"type": "object", "properties": {"name": {"type": "string"}}}});
    assert_eq!(json_body(either, None, user), json!({"name": "Ada"}));
    // Properties beside a `$ref` (OpenAPI 3.1) are not sampled, and that is said.
    let beside = json!({"$ref": "#/components/schemas/Base", "properties": {"tenantId": {"type": "string", "example": "t1"}}});
    let op = only(with(
        json!({"requestBody": {"content": {"application/json": {"schema": beside}}}}),
        json!({"Base": {"type": "object"}}),
    ));
    assert_eq!(op.request["body"]["json"], json!({}));
    assert_eq!(
        op.todo,
        [
            "`body` has schema keywords beside its `$ref` (#/components/schemas/Base) that the sample does not apply: check its fields"
        ]
    );
    // A read-only field stays out when a later `allOf` part knows nothing of it.
    let parts = json!({"allOf": [
        {"properties": {"id": {"type": "integer", "readOnly": true}}},
        {"properties": {"name": {"type": "string"}}}
    ]});
    assert_eq!(
        json_body(parts, Some(json!({"id": 7, "name": "Ada"})), json!({})),
        json!({"name": "Ada"})
    );
    // Examples count for their size: repeated in lists they end the sample at its limit.
    let values: Vec<u32> = (0..100).collect();
    let leaf = json!({"type": "object", "example": {"values": values}});
    let lists = json!({"type": "array", "minItems": 20, "items": {"type": "array", "minItems": 20, "items": leaf}});
    let op = only(with(
        json!({"requestBody": {"content": {"application/json": {"schema": lists}}}}),
        json!({}),
    ));
    assert!(
        op.todo.iter().any(|todo| todo.contains("cut short")),
        "{:?}",
        op.todo
    );
    let integers = op.request["body"]["json"].to_string().matches(',').count();
    assert!(integers < 21_000, "{integers}");
    // An exploded matrix list writes an empty item as the name alone.
    let matrix = only(
        json!({"openapi": "3.0.0", "paths": {"/a{id}": {"get": {"parameters": [
            {"name": "id", "in": "path", "style": "matrix", "explode": true, "example": ["", "x"]}
        ]}}}}),
    );
    assert_eq!(matrix.request["path"], "/a;id;id=x");
    // A bound that is a multiple of the step is the value.
    assert_eq!(
        json_body(
            json!({"type": "number", "minimum": 0.07, "maximum": 0.07, "multipleOf": 0.01}),
            None,
            json!({})
        ),
        json!(0.07)
    );
}

#[test]
fn what_the_fourth_review_found_holds() {
    // Parameters join a server's own query.
    let gateway = only(
        json!({"openapi": "3.0.0", "servers": [{"url": "https://api.example/gateway?route="}], "paths": {"/pets": {"get": {"parameters": [
            {"name": "tag", "in": "query", "example": ["a", "b"], "schema": {"type": "array"}},
            {"name": "q", "in": "query", "example": "x"}
        ]}}}}),
    );
    assert_eq!(
        gateway.request["path"],
        "/gateway?route=/pets&tag=a&tag=b&q=x"
    );
    assert!(gateway.request.get("query").is_none());
    // An example on a schema between the alternative and its target is complete.
    let either = json!({"properties": {"note": {"type": "string"}}, "oneOf": [{"$ref": "#/components/schemas/Alias"}]});
    let schemas = json!({
        "Alias": {"$ref": "#/components/schemas/User", "example": {"name": "Ada"}},
        "User": {"type": "object", "properties": {"name": {"type": "string"}}}
    });
    assert_eq!(json_body(either, None, schemas), json!({"name": "Ada"}));
    // A read-only field inside an example's object stays out after a part that says nothing.
    let parts = json!({"allOf": [
        {"properties": {"profile": {"type": "object", "properties": {"id": {"type": "integer", "readOnly": true}}}}},
        {"type": "object"}
    ]});
    assert_eq!(
        json_body(
            parts,
            Some(json!({"profile": {"id": 7, "name": "Ada"}})),
            json!({})
        ),
        json!({"profile": {"name": "Ada"}})
    );
    // A large example is worked through to its end: every read-only field is taken out.
    let items: Vec<_> = (0..8000).map(|_| json!({"id": 7})).collect();
    let list = json!({"type": "array", "example": items, "items": {"type": "object", "properties": {"id": {"type": "integer", "readOnly": true}}}});
    let body = json_body(list, None, json!({}));
    assert_eq!(body.as_array().unwrap().len(), 8000);
    assert!(
        body.as_array()
            .unwrap()
            .iter()
            .all(|item| item == &json!({}))
    );
    // Examples of parameters and bodies count too: one that is too large is left out.
    let values: Vec<u32> = (0..30_000).collect();
    let big = only(with(
        json!({"requestBody": {"content": {"application/json": {"example": {"values": values}, "schema": {"type": "object"}}}}}),
        json!({}),
    ));
    assert!(
        big.todo.iter().any(|todo| todo.contains("cut short")),
        "{:?}",
        big.todo
    );
    assert_eq!(big.request["body"]["json"], json!({}));
    // OpenAPI 3.0: what stands beside a `$ref` is ignored, without a remark.
    let old = only(
        json!({"openapi": "3.0.3", "paths": {"/a": {"post": {"requestBody": {"content": {"application/json": {"schema":
        {"$ref": "#/components/schemas/Base", "properties": {"tenantId": {"type": "string"}}}}}}}}}, "components": {"schemas": {"Base": {"type": "object"}}}}),
    );
    assert_eq!(old.request["body"]["json"], json!({}));
    assert!(old.todo.is_empty());
}

#[test]
fn what_the_fifth_review_found_holds() {
    // Parts that share components over many levels are walked to an end, with an example
    // too: forty levels of two parts each are a million million ways to the same schema.
    let mut schemas = serde_json::Map::new();
    for level in 0..40 {
        let next = json!({"$ref": format!("#/components/schemas/L{}", level + 1)});
        schemas.insert(format!("L{level}"), json!({"allOf": [next, next]}));
    }
    schemas.insert("L40".into(), json!({"type": "object"}));
    let started = std::time::Instant::now();
    let op = only(with(
        json!({"requestBody": {"content": {"application/json": {"example": {}, "schema": {"$ref": "#/components/schemas/L0"}}}}}),
        schemas.into(),
    ));
    assert!(started.elapsed().as_secs() < 10);
    assert!(
        op.todo.iter().any(|todo| todo.contains("cut short")),
        "{:?}",
        op.todo
    );
    // Keywords beside a `$ref` are said in every version that reads them, 3.2 as 3.1.
    let later = only(
        json!({"openapi": "3.2.0", "paths": {"/a": {"post": {"requestBody": {"content": {"application/json": {"schema":
        {"$ref": "#/components/schemas/Base", "properties": {"tenantId": {"type": "string"}}}}}}}}}, "components": {"schemas": {"Base": {"type": "object"}}}}),
    );
    assert_eq!(later.todo.len(), 1, "{:?}", later.todo);
    assert!(later.todo[0].contains("beside its `$ref`"));
    // A supplied example counts whole: one of exactly the limit's size no longer fits.
    let values: Vec<u32> = (0..20_000).collect();
    let exact = only(with(
        json!({"requestBody": {"content": {"application/json": {"example": values, "schema": {"type": "array"}}}}}),
        json!({}),
    ));
    assert!(
        exact.todo.iter().any(|todo| todo.contains("cut short")),
        "{:?}",
        exact.todo
    );
}

#[test]
fn the_search_for_file_fields_ends_too() {
    // The shared parts of the fifth review, as a multipart body with a field to classify.
    let mut schemas = serde_json::Map::new();
    for level in 0..40 {
        let next = json!({"$ref": format!("#/components/schemas/L{}", level + 1)});
        schemas.insert(format!("L{level}"), json!({"allOf": [next, next]}));
    }
    schemas.insert("L40".into(), json!({"type": "object"}));
    schemas["L0"]["properties"] = json!({"note": {"type": "string"}});
    let started = std::time::Instant::now();
    let op = only(with(
        json!({"requestBody": {"content": {"multipart/form-data": {"example": {"note": "ok"}, "schema": {"$ref": "#/components/schemas/L0"}}}}}),
        schemas.into(),
    ));
    assert!(started.elapsed().as_secs() < 10);
    assert!(
        op.todo
            .iter()
            .any(|todo| todo.contains("cut short") && todo.contains("files")),
        "{:?}",
        op.todo
    );
}

#[test]
fn what_the_seventh_review_found_holds() {
    // A server variable's default is text, not a template to expand again.
    let server = bt_import::openapi::convert(
        &json!({"openapi": "3.0.0", "servers": [{"url": "https://{host}/{a}/{b}", "variables": {
        "host": {"default": "api.example"}, "a": {"default": "{b}{b}"}, "b": {"default": "x"}
    }}], "paths": {"/p": {"get": {}}}})
        .to_string(),
        "api.json",
    )
    .unwrap();
    assert_eq!(server.server.as_deref(), Some("https://api.example"));
    assert_eq!(
        server.groups[0].operations[0].request["path"],
        "/{b}{b}/x/p"
    );
    // A file beside the alternatives of a multipart body is a file.
    let upload = only(
        json!({"openapi": "3.0.0", "paths": {"/a": {"post": {"requestBody": {"content": {"multipart/form-data": {"schema": {
            "type": "object",
            "properties": {"attachment": {"type": "string", "format": "binary"}},
            "oneOf": [{"properties": {"title": {"type": "string", "example": "t"}}}, {"properties": {"other": {"type": "string"}}}]
        }}}}}}}}),
    );
    assert_eq!(
        upload.request["body"]["multipart"]["fields"],
        json!({"title": "t"})
    );
    assert_eq!(
        upload.todo,
        ["add the file for attachment to the multipart body's `files`"]
    );
    // What two parts say of one object adds up.
    let parts = json!({"allOf": [
        {"properties": {"address": {"type": "object", "properties": {"street": {"type": "string", "example": "Main"}}}}},
        {"properties": {"address": {"type": "object", "properties": {"postcode": {"type": "string", "example": "1000"}}}}}
    ]});
    assert_eq!(
        json_body(parts, None, json!({})),
        json!({"address": {"street": "Main", "postcode": "1000"}})
    );
    // References that go round are refused with the place; a short chain is followed.
    let round = json!({"openapi": "3.0.0", "paths": {"/a": {"get": {"parameters": [{"$ref": "#/components/parameters/A"}]}}},
        "components": {"parameters": {"A": {"$ref": "#/components/parameters/B"}, "B": {"$ref": "#/components/parameters/A"}}}});
    let error = bt_import::openapi::convert(&round.to_string(), "api.json").unwrap_err();
    assert!(
        error.starts_with("GET /a: the references from #/components/parameters/")
            && error.contains("go round"),
        "{error}"
    );
}

#[test]
fn what_the_eighth_review_found_holds() {
    let convert = |document: serde_json::Value| {
        bt_import::openapi::convert(&document.to_string(), "api.json").unwrap()
    };
    // The same server spelled another way is the same server: its requests stay relative.
    let same = convert(
        json!({"openapi": "3.0.0", "servers": [{"url": "https://prod.example/v1"}], "paths": {
            "/orders": {"get": {"servers": [{"url": "HTTPS://Prod.Example:443/v2"}]}}
        }}),
    );
    assert_eq!(same.groups[0].operations[0].request["path"], "/v2/orders");
    // A relative server with a URL in its query is still relative.
    let relative = convert(
        json!({"openapi": "3.0.0", "servers": [{"url": "/gateway?target=https://upstream.example"}], "paths": {"/a": {"get": {}}}}),
    );
    assert_eq!(relative.server, None);
    assert_eq!(
        relative.groups[0].operations[0].request["path"],
        "/gateway?target=https://upstream.example/a"
    );

    // A schema that only constrains is a rule, not the value: the object stays an object.
    let contact = json!({"type": "object", "properties": {"email": {"type": "string", "example": "a@b.c"}, "phone": {"type": "string", "example": "1"}},
        "oneOf": [{"required": ["email"]}, {"required": ["phone"]}]});
    assert_eq!(
        json_body(contact, None, json!({})),
        json!({"email": "a@b.c", "phone": "1"})
    );
    let ruled = json!({"allOf": [{"type": "object", "properties": {"email": {"type": "string", "example": "a@b.c"}}}, {"required": ["email"]}]});
    assert_eq!(json_body(ruled, None, json!({})), json!({"email": "a@b.c"}));
    // A read-only field one part forbids is out, whatever another part put in.
    let parts = json!({"allOf": [
        {"properties": {"profile": {"type": "object", "properties": {"id": {"type": "integer", "default": 7}}}}},
        {"properties": {"profile": {"type": "object", "properties": {"id": {"type": "integer", "readOnly": true}, "name": {"type": "string", "default": "Ada"}}}}}
    ]});
    assert_eq!(
        json_body(parts, None, json!({})),
        json!({"profile": {"name": "Ada"}})
    );
    // A dictionary: its required entries are sampled, and read-only fields of its entries
    // are taken out of an example.
    let dictionary = json!({"type": "object", "required": ["tenant"], "additionalProperties": {"type": "string", "example": "t"}});
    assert_eq!(
        json_body(dictionary, None, json!({})),
        json!({"tenant": "t"})
    );
    let people = json!({"type": "object", "additionalProperties": {"type": "object", "properties": {"id": {"type": "integer", "readOnly": true}}}});
    assert_eq!(
        json_body(
            people,
            Some(json!({"alice": {"id": 7, "name": "Ada"}})),
            json!({})
        ),
        json!({"alice": {"name": "Ada"}})
    );

    // Credentials the API asks for are said once per scheme.
    let secured = convert(
        json!({"openapi": "3.0.0", "security": [{"Key": []}], "paths": {"/a": {"get": {}}, "/b": {"get": {}}, "/open": {"get": {"security": []}},
        "/token": {"get": {"security": [{"Bearer": []}]}}},
        "components": {"securitySchemes": {"Key": {"type": "apiKey", "in": "header", "name": "X-API-Key"}, "Bearer": {"type": "http", "scheme": "bearer"}}}}),
    );
    assert_eq!(
        secured.notes,
        [
            "Authentication not included: the API asks for an API key in the header `X-API-Key` (scheme `Key`). Add it to the profile or the requests",
            "Authentication not included: the API asks for a bearer token in the `Authorization` header (scheme `Bearer`). Add it to the profile or the requests",
        ]
    );
    // What was not read of a path is said: fields beside its `$ref`, OpenAPI 3.2's operations.
    let paths = convert(json!({"openapi": "3.2.0", "paths": {
        "/orders": {"$ref": "#/components/pathItems/Common", "post": {}},
        "/items": {"get": {}, "query": {}, "additionalOperations": {"COPY": {}}}
    }, "components": {"pathItems": {"Common": {"get": {}}}}}));
    assert_eq!(paths.operations().count(), 2);
    assert_eq!(
        paths.notes,
        [
            "Not read: what the path /orders says beside its `$ref`. Check its operations, parameters and server",
            "Not imported: `query` of the path /items",
            "Not imported: `additionalOperations` of the path /items",
        ]
    );
    // A media type that is a reference is read.
    let media = only(
        json!({"openapi": "3.2.0", "paths": {"/a": {"post": {"requestBody": {"content": {"application/json": {"$ref": "#/components/mediaTypes/Order"}}}}}},
        "components": {"mediaTypes": {"Order": {"schema": {"type": "object", "properties": {"sku": {"type": "string", "example": "s1"}}}}}}}),
    );
    assert_eq!(media.request["body"]["json"], json!({"sku": "s1"}));

    // Lists and objects in forms, parts with headers and typed parameters are left to check.
    let form = only(json!({"openapi": "3.1.0", "paths": {"/a": {"post": {
        "parameters": [{"name": "filter", "in": "query", "content": {"application/xml": {"schema": {"type": "object", "properties": {"a": {"type": "string"}}}}}}],
        "requestBody": {"content": {"application/x-www-form-urlencoded": {
            "schema": {"type": "object", "properties": {"tags": {"type": "array", "example": ["a", "b"], "items": {"type": "string"}}, "note": {"type": "string", "example": "n"}}},
            "encoding": {"note": {"headers": {"X-Part-ID": {"schema": {"type": "string"}}}}}
        }}}
    }}}}));
    assert_eq!(
        form.request["body"],
        json!({"form": {"tags": "a,b", "note": "n"}})
    );
    assert_eq!(form.todo.len(), 3, "{:?}", form.todo);
    assert!(
        form.todo[2].contains("the parameter `filter` is application/xml"),
        "{:?}",
        form.todo
    );
    assert!(
        form.todo[0].contains("the field `note` has headers of its own"),
        "{:?}",
        form.todo
    );
    assert!(
        form.todo[1].contains("the form field `tags` holds a list or an object"),
        "{:?}",
        form.todo
    );
}

#[test]
fn names_the_loader_and_a_modules_wrapper_use_do_not_name_functions() {
    let dir = bt_test_support::TestDir::new("openapi-names");
    let document = json!({"openapi": "3.0.0", "info": {"title": "T"}, "security": [{"Key": []}], "paths": {
        "/a": {"get": {"tags": ["t"], "operationId": "exports"}},
        "/b": {"get": {"tags": ["t"], "operationId": "listOrders"}},
        "/c": {"get": {"tags": ["t"], "operationId": "__btListOrders"}},
        "/d": {"get": {"tags": ["t"], "operationId": "require"}}
    }, "components": {"securitySchemes": {"Key": {"type": "apiKey", "in": "header", "name": "X-API-Key"}}}});
    let source = dir.join("api.json");
    fs::write(&source, document.to_string()).unwrap();
    let out = dir.join("out");
    let imported = bt_import::openapi::project::import(&source, &out).unwrap();
    bt_plan::typescript::prepare(&out.join("breaktest.config.ts")).unwrap();
    let code = fs::read_to_string(out.join("api/api/t.ts")).unwrap();
    for name in ["exports", "require", "__btListOrders"] {
        assert!(!code.contains(&format!("function {name}(")), "{code}");
    }
    assert!(
        code.contains("function listOrders(") && code.contains("function btListOrders("),
        "{code}"
    );
    // What holds for the whole document is in the report.
    assert!(
        imported
            .notes
            .iter()
            .any(|note| note.contains("API key in the header `X-API-Key`")),
        "{:?}",
        imported.notes
    );
}

#[test]
fn what_the_ninth_review_found_holds() {
    let convert = |document: serde_json::Value| {
        bt_import::openapi::convert(&document.to_string(), "api.json").unwrap()
    };
    // One host has one spelling, an IPv6 address too; credentials are not part of it.
    let same = convert(
        json!({"openapi": "3.0.0", "servers": [{"url": "https://[2001:db8::1]/v1"}], "paths": {
            "/orders": {"get": {"servers": [{"url": "https://[2001:0db8:0:0:0:0:0:1]/v2"}]}}
        }}),
    );
    assert_eq!(same.groups[0].operations[0].request["path"], "/v2/orders");
    assert_eq!(same.server.as_deref(), Some("https://[2001:db8::1]"));
    // A name the loader keeps for itself, however the id spelled it.
    let named = convert(
        json!({"openapi": "3.0.0", "paths": {"/a": {"get": {"operationId": "-__btListOrders"}}}}),
    );
    assert_eq!(named.groups[0].operations[0].function, "btListOrders");
    // A name that may be a pattern property is not an entry of the dictionary.
    let patterned = json!({"type": "object", "required": ["x-client"], "patternProperties": {"^x-": {"type": "string"}}, "additionalProperties": {"readOnly": true}});
    assert_eq!(
        json_body(patterned, Some(json!({"x-client": "mobile"})), json!({})),
        json!({"x-client": "mobile"})
    );
    // Alternatives that only constrain: the sample has all the fields, and says so.
    let contact = json!({"type": "object", "properties": {"email": {"type": "string", "example": "a@b.c"}, "phone": {"type": "string", "example": "1"}},
        "oneOf": [{"required": ["email"]}, {"required": ["phone"]}]});
    let op = only(with(
        json!({"requestBody": {"content": {"application/json": {"schema": contact}}}}),
        json!({}),
    ));
    assert_eq!(
        op.todo,
        [
            "`body` allows one of several sets of fields and the sample has all of them: remove the ones that do not go together"
        ]
    );
    // A dictionary entry required by a part that only constrains is sampled.
    let dictionary = json!({"type": "object", "additionalProperties": {"type": "string", "example": "t"}, "allOf": [{"required": ["tenant"]}]});
    assert_eq!(
        json_body(dictionary, None, json!({})),
        json!({"tenant": "t"})
    );
    // A security scheme defined elsewhere is still named; a client certificate is called one.
    let secured = convert(
        json!({"openapi": "3.1.0", "security": [{"Key": [], "Cert": []}], "paths": {"/a": {"get": {}}},
        "components": {"securitySchemes": {"Key": {"$ref": "./common.json#/components/securitySchemes/Key"}, "Cert": {"type": "mutualTLS"}}}}),
    );
    assert_eq!(
        secured.notes,
        [
            "Authentication not included: the API asks for credentials (scheme `Key`). Add it to the profile or the requests",
            "Authentication not included: the API asks for a TLS client certificate (scheme `Cert`). Add it to the profile or the requests",
        ]
    );
    // Swagger lists in a path and a header are joined as their collectionFormat says.
    let pipes = only(
        json!({"swagger": "2.0", "paths": {"/orders/{ids}": {"get": {"parameters": [
            {"name": "ids", "in": "path", "required": true, "type": "array", "items": {"type": "integer"}, "default": [10, 20], "collectionFormat": "pipes"},
            {"name": "X-Ids", "in": "header", "type": "array", "items": {"type": "integer"}, "default": [1, 2], "collectionFormat": "ssv"}
        ]}}}}),
    );
    assert_eq!(pipes.request["path"], "/orders/10|20");
    assert_eq!(pipes.request["headers"]["X-Ids"], "1 2");
    // An item that holds the separator is encoded on its own: the separator stays one.
    let brands = only(
        json!({"openapi": "3.0.0", "paths": {"/a": {"get": {"parameters": [
            {"name": "brand", "in": "query", "explode": false, "example": ["ACME, Inc.", "North"], "schema": {"type": "array"}},
            {"name": "q", "in": "query", "example": "x"}
        ]}}}}),
    );
    assert_eq!(brands.request["path"], "/a?brand=ACME%2C%20Inc.,North&q=x");
    assert!(brands.request.get("query").is_none());
    // A path item that says more beside a `$ref` further along is noted too.
    let chained = convert(
        json!({"openapi": "3.1.0", "servers": [{"url": "https://us.example"}], "paths": {"/orders": {"$ref": "#/components/pathItems/Regional"}},
        "components": {"pathItems": {"Regional": {"$ref": "#/components/pathItems/Base", "servers": [{"url": "https://eu.example"}]}, "Base": {"get": {}}}}}),
    );
    assert_eq!(chained.notes.len(), 1);
    assert!(chained.notes[0].starts_with("Not read: what the path /orders says beside its `$ref`"));
    // A parameter's media type that is a reference is read.
    let filter = only(
        json!({"openapi": "3.2.0", "paths": {"/a": {"get": {"parameters": [
        {"name": "filter", "in": "query", "content": {"application/json": {"$ref": "#/components/mediaTypes/Filter"}}}
    ]}}}, "components": {"mediaTypes": {"Filter": {"example": {"status": "open"}}}}}),
    );
    assert_eq!(
        filter.request["query"],
        json!({"filter": "{\"status\":\"open\"}"})
    );
    // The file search and the sample take the same alternative.
    let upload = only(
        json!({"openapi": "3.0.0", "paths": {"/a": {"post": {"requestBody": {"content": {"multipart/form-data": {"schema": {
            "anyOf": [{"required": ["url"]}, {"type": "object", "required": ["file"], "properties": {"file": {"type": "string", "format": "binary"}, "title": {"type": "string", "example": "t"}}}]
        }}}}}}}}),
    );
    assert_eq!(
        upload.request["body"]["multipart"]["fields"],
        json!({"title": "t"})
    );
    assert_eq!(
        upload.todo,
        ["add the file for file to the multipart body's `files`"]
    );
}

#[test]
fn a_swagger_path_list_keeps_its_separators() {
    // Each item is encoded; the comma between them is the separator, as csv is by default.
    let csv = only(
        json!({"swagger": "2.0", "paths": {"/orders/{ids}": {"get": {"parameters": [
            {"name": "ids", "in": "path", "required": true, "type": "array", "items": {"type": "string"}, "default": ["a,b", "c"]}
        ]}}}}),
    );
    assert_eq!(csv.request["path"], "/orders/a%2Cb,c");
    let spaced = only(
        json!({"swagger": "2.0", "paths": {"/orders/{ids}": {"get": {"parameters": [
            {"name": "ids", "in": "path", "required": true, "type": "array", "items": {"type": "string"}, "default": ["a", "b"], "collectionFormat": "ssv"}
        ]}}}}),
    );
    assert_eq!(spaced.request["path"], "/orders/a%20b");
    // The remark about sets of fields is for objects: a number with alternatives has none.
    let number = only(with(
        json!({"requestBody": {"content": {"application/json": {"schema":
        {"type": "integer", "oneOf": [{"maximum": 0}, {"minimum": 1}]}}}}}),
        json!({}),
    ));
    assert!(number.todo.is_empty(), "{:?}", number.todo);
}

#[test]
fn a_new_project_is_made_aside_and_moved_into_place() {
    let dir = bt_test_support::TestDir::new("openapi-aside");
    let source = dir.join("api.json");
    fs::write(&source, shop().to_string()).unwrap();
    let listing = |folder: &std::path::Path| {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    // A project that is made: its paths are the place it was asked for, nothing is left
    // beside it.
    let out = dir.join("made");
    let imported = bt_import::openapi::project::import(&source, &out).unwrap();
    assert_eq!(imported.config, out.join("breaktest.config.ts"));
    assert_eq!(imported.folder, out.join("api/api"));
    assert!(imported.config.exists() && imported.folder.join("pets.ts").exists());
    assert_eq!(listing(&dir), ["api.json", "made"]);
    // A file where the project should go: the import fails, the file stays as it is, and
    // nothing of the import is left.
    let taken = dir.join("taken");
    fs::write(&taken, "mine").unwrap();
    assert!(bt_import::openapi::project::import(&source, &taken).is_err());
    assert_eq!(fs::read_to_string(&taken).unwrap(), "mine");
    assert_eq!(listing(&dir), ["api.json", "made", "taken"]);
    // The remark about sets of fields also holds for fields that come from `allOf`.
    let contact = json!({"allOf": [{"type": "object", "properties": {"email": {"type": "string"}, "phone": {"type": "string"}}}],
        "oneOf": [{"required": ["email"]}, {"required": ["phone"]}]});
    let op = only(with(
        json!({"requestBody": {"content": {"application/json": {"schema": contact}}}}),
        json!({}),
    ));
    assert_eq!(op.todo.len(), 1, "{:?}", op.todo);
    assert!(op.todo[0].contains("allows one of several sets of fields"));
    // A number under the same kind of alternatives has no fields to remove.
    let number = json!({"allOf": [{"type": "integer"}], "oneOf": [{"maximum": 0}, {"minimum": 1}]});
    let op = only(with(
        json!({"requestBody": {"content": {"application/json": {"schema": number}}}}),
        json!({}),
    ));
    assert!(op.request["body"]["json"].is_i64(), "{}", op.request);
    assert!(op.todo.is_empty(), "{:?}", op.todo);
}

#[test]
fn what_a_real_document_showed_holds() {
    // A success without a body: the error's type is not what the request accepts.
    let silent = only(
        json!({"openapi": "3.0.4", "paths": {"/a": {"post": {"responses": {
        "204": {"description": "done"}, "default": {"content": {"application/problem+json": {}}}}}}}}),
    );
    assert!(
        silent.request.get("headers").is_none(),
        "{}",
        silent.request
    );
    // Only `default` described: it is the answer.
    let only_default = only(
        json!({"openapi": "3.0.4", "paths": {"/a": {"get": {"responses": {
        "default": {"content": {"application/json": {}}}}}}}}),
    );
    assert_eq!(
        only_default.request["headers"]["Accept"],
        "application/json"
    );
    // A discriminator: the first mapped schema is sampled, and its property names it.
    let result = json!({"$ref": "#/components/schemas/Result"});
    let schemas = json!({
        "Result": {"type": "object", "required": ["_type"], "properties": {"_type": {"type": "string"}},
            "discriminator": {"propertyName": "_type", "mapping": {"Money": "#/components/schemas/Money", "Ticket": "#/components/schemas/Ticket"}}},
        "Money": {"allOf": [{"$ref": "#/components/schemas/Result"}, {"type": "object", "properties": {"amount": {"type": "integer", "example": 5}}}]},
        "Ticket": {"allOf": [{"$ref": "#/components/schemas/Result"}, {"type": "object", "properties": {"draw": {"type": "string"}}}]}
    });
    assert_eq!(
        json_body(result, None, schemas.clone()),
        json!({"_type": "Money", "amount": 5})
    );
    // Reached through one of the mapped schemas, the property names that one.
    let ticket = json!({"oneOf": [{"$ref": "#/components/schemas/Ticket"}, {"$ref": "#/components/schemas/Money"}]});
    let sampled = json_body(ticket, None, schemas);
    assert_eq!(sampled["_type"], "Ticket");
    assert!(
        sampled.get("draw").is_some() && sampled.get("amount").is_none(),
        "{sampled}"
    );
    // A scheme that is defined and required nowhere is still said.
    let defined = bt_import::openapi::convert(
        &json!({"openapi": "3.0.4", "security": [{}], "paths": {"/a": {"get": {}}},
        "components": {"securitySchemes": {"Bearer": {"type": "http", "scheme": "bearer"}}}})
        .to_string(),
        "api.json",
    )
    .unwrap();
    assert_eq!(
        defined.notes,
        [
            "Authentication may be needed: the document defines a bearer token in the `Authorization` header (scheme `Bearer`) without saying which operations use it"
        ]
    );
    // A URL is a document too: its last part names it, its host the folder.
    let address = std::path::Path::new("https://shop-api.example:8443/swagger/v1/swagger.json");
    assert_eq!(
        bt_import::openapi::project::url(address),
        Some("https://shop-api.example:8443/swagger/v1/swagger.json")
    );
    assert_eq!(
        bt_import::openapi::project::names(address),
        ("swagger.json".to_owned(), "shop-api".to_owned())
    );
    let file = std::path::Path::new("/tmp/shop api.json");
    assert_eq!(bt_import::openapi::project::url(file), None);
    assert_eq!(
        bt_import::openapi::project::names(file),
        ("shop api.json".to_owned(), "shop api".to_owned())
    );
}

#[test]
fn a_document_from_a_url_is_where_it_was_fetched_and_keeps_no_secrets() {
    use bt_import::openapi::project::{names, shown, url};
    use std::path::Path;
    // What signs in to fetch the document is not shown or written anywhere.
    assert_eq!(
        shown("https://reader:password@docs.example/v1/openapi.json?token=abc#x"),
        "https://docs.example/v1/openapi.json"
    );
    // The scheme in any case; a folder name a file system takes.
    assert!(url(Path::new("HTTPS://docs.example/openapi.json")).is_some());
    assert_eq!(names(Path::new("http://[::1]:8000/openapi.json")).1, "1");
    let at = |document: serde_json::Value, location: &str| {
        bt_import::openapi::convert_at(&document.to_string(), "api.json", Some(location)).unwrap()
    };
    // No server named: the host the document was at (after any redirect) is the server.
    let plain = at(
        json!({"openapi": "3.0.4", "paths": {"/health": {"get": {}}}}),
        "https://staging.example",
    );
    assert_eq!(plain.server.as_deref(), Some("https://staging.example"));
    assert_eq!(plain.groups[0].operations[0].request["path"], "/health");
    assert!(plain.fetched && plain.notes.is_empty());
    // A path as an operation's own server is at the document's host, not the named server's.
    let mixed = at(
        json!({"openapi": "3.0.4", "servers": [{"url": "https://prod.example/v1"}], "paths": {
            "/health": {"get": {"servers": [{"url": "/internal"}]}},
            "/orders": {"get": {}}
        }}),
        "https://staging.example",
    );
    assert_eq!(mixed.server.as_deref(), Some("https://prod.example"));
    let requests: Vec<_> = mixed.operations().map(|op| op.request.clone()).collect();
    assert_eq!(
        requests[0]["url"],
        "https://staging.example/internal/health"
    );
    assert_eq!(requests[1]["path"], "/v1/orders");
    // An operation's own server is said in full even when it is the host the document
    // was at: in an open project the profile may be elsewhere.
    let own = at(
        json!({"openapi": "3.0.4", "paths": {
            "/health": {"get": {"servers": [{"url": "https://docs.example/internal"}]}},
            "/ping": {"get": {"servers": [{"url": "/internal"}]}},
            "/plain": {"get": {}}
        }}),
        "https://docs.example",
    );
    let requests: Vec<_> = own.operations().map(|op| op.request.clone()).collect();
    assert_eq!(requests[0]["url"], "https://docs.example/internal/health");
    assert_eq!(requests[1]["url"], "https://docs.example/internal/ping");
    assert_eq!(requests[2]["path"], "/plain");
    // Without a known location (a file, or a host that cannot be addressed) such a path
    // goes to the profile's address, and the function says to check it.
    let unknown = bt_import::openapi::convert(
        &json!({"openapi": "3.0.4", "servers": [{"url": "https://prod.example/v1"}], "paths": {
            "/orders": {"post": {"servers": [{"url": "/internal"}]}}
        }})
        .to_string(),
        "api.json",
    )
    .unwrap();
    let order = &unknown.groups[0].operations[0];
    assert_eq!(order.request["path"], "/internal/orders");
    assert_eq!(order.todo.len(), 1);
    assert!(
        order.todo[0].contains("a server of its own given as a path (`/internal`)"),
        "{:?}",
        order.todo
    );
    // A key in such a server's query is in the request, and nowhere else.
    let keyed = bt_import::openapi::convert(
        &json!({"openapi": "3.0.4", "servers": [{"url": "https://prod.example"}], "paths": {
            "/orders": {"post": {"servers": [{"url": "/gateway?api_key=sk_example&route="}]}}
        }})
        .to_string(),
        "api.json",
    )
    .unwrap();
    let order = &keyed.groups[0].operations[0];
    assert_eq!(
        order.request["path"],
        "/gateway?api_key=sk_example&route=/orders"
    );
    assert!(
        order.todo[0].contains("(`/gateway`)") && !order.todo[0].contains("sk_example"),
        "{:?}",
        order.todo
    );
    // A URL that cannot be taken apart gives nothing of its text to a name.
    assert_eq!(
        names(Path::new("http://docs.123/openapi?token=abc")),
        ("the OpenAPI document".to_owned(), "openapi".to_owned())
    );
    assert_eq!(shown("http://docs.123/openapi?token=abc"), "the URL");
    // Swagger without a host: the document's host, with the scheme the document asks for.
    let swagger = at(
        json!({"swagger": "2.0", "schemes": ["https"], "paths": {"/a": {"get": {}}}}),
        "http://docs.example",
    );
    assert_eq!(swagger.server.as_deref(), Some("https://docs.example"));
}

#[test]
fn a_discriminator_names_what_was_sampled_and_changes_nothing_else() {
    let schemas = json!({
        "Cat": {"type": "object", "properties": {"kind": {"type": "string"}, "lives": {"type": "integer", "example": 9}}},
        "Named": {"type": "object", "example": {"kind": "feline", "name": "Milo"}, "properties": {"kind": {"type": "string"}}},
        "NullValue": {"type": "null", "const": null}
    });
    // Beside `oneOf` the alternative is chosen as ever, with the fields beside it; the
    // discriminator's property names it.
    let pet = json!({"type": "object", "required": ["tenantId"], "properties": {"tenantId": {"type": "string", "example": "t1"}},
        "oneOf": [{"$ref": "#/components/schemas/Cat"}],
        "discriminator": {"propertyName": "kind", "mapping": {"cat": "Cat"}}});
    assert_eq!(
        json_body(pet, None, schemas.clone()),
        json!({"kind": "cat", "lives": 9, "tenantId": "t1"})
    );
    // A part beside the alternatives that also describes the property does not replace
    // the name, and an enum's first value is not taken for the choice.
    let merged = json!({"oneOf": [{"$ref": "#/components/schemas/Cat"}], "allOf": [{"properties": {"kind": {"type": "string"}}}],
        "discriminator": {"propertyName": "kind", "mapping": {"cat": "Cat"}}});
    assert_eq!(json_body(merged, None, schemas.clone())["kind"], "cat");
    let listed = json!({"oneOf": [{"$ref": "#/components/schemas/Listed"}],
        "discriminator": {"propertyName": "kind", "mapping": {"dog": "Dog", "cat": "Listed"}}});
    let more = json!({"Listed": {"type": "object", "properties": {"kind": {"type": "string", "enum": ["dog", "cat"]}}}, "Dog": {"type": "object"}});
    assert_eq!(json_body(listed, None, more), json!({"kind": "cat"}));
    // A mapping without alternatives: the mapped schema's own example is left as it is,
    // and a schema in another file is not followed.
    let base = json!({"type": "object", "discriminator": {"propertyName": "kind", "mapping": {"cat": "Sampled"}}});
    let sampled = json!({"Sampled": {"type": "object", "example": {"name": "Milo"}}});
    assert_eq!(json_body(base, None, sampled), json!({"name": "Milo"}));
    let elsewhere = json!({"type": "object", "properties": {"kind": {"type": "string", "example": "x"}},
        "discriminator": {"propertyName": "kind", "mapping": {"cat": "https://schemas.example/cat.json"}}});
    assert_eq!(json_body(elsewhere, None, json!({})), json!({"kind": "x"}));
    // An example on the alternative a mapped schema is sampled as is left alone too.
    let deep = json!({"type": "object", "discriminator": {"propertyName": "kind", "mapping": {"cat": "Wrapped", "feline": "Wrapped"}}});
    let wrapped = json!({"Wrapped": {"oneOf": [{"type": "object", "example": {"kind": "feline", "name": "Milo"}}]}});
    assert_eq!(
        json_body(deep, None, wrapped),
        json!({"kind": "feline", "name": "Milo"})
    );
    // A discriminator property that is read-only is not sent.
    let locked = json!({"oneOf": [{"$ref": "#/components/schemas/Cat"}],
        "properties": {"kind": {"type": "string", "readOnly": true}},
        "discriminator": {"propertyName": "kind", "mapping": {"cat": "Cat"}}});
    let filter = only(with(
        json!({"parameters": [{"name": "filter", "in": "query", "content": {"application/json": {"schema": locked}}}]}),
        schemas.clone(),
    ));
    assert_eq!(filter.request["query"]["filter"], "{\"lives\":9}");
    // A read-only discriminator still says which schema is sampled; only its name is not sent.
    let unnamed = json!({"type": "object", "properties": {"kind": {"type": "string", "readOnly": true}},
        "discriminator": {"propertyName": "kind", "mapping": {"cat": "Exampled"}}});
    assert_eq!(
        json_body(
            unnamed,
            None,
            json!({"Exampled": {"type": "object", "example": {"lives": 9}}})
        ),
        json!({"lives": 9})
    );
    let made = json!({"type": "object", "properties": {"kind": {"type": "string", "readOnly": true}},
        "discriminator": {"propertyName": "kind", "mapping": {"cat": "Cat"}}});
    assert_eq!(json_body(made, None, schemas.clone()), json!({"lives": 9}));
    // A read-only field an example brings is out of a parameter as it is of a body.
    let exampled = json!({"type": "object", "properties": {"kind": {"type": "string", "readOnly": true}},
        "discriminator": {"propertyName": "kind", "mapping": {"cat": "Whole"}}});
    let whole = json!({"Whole": {"type": "object", "example": {"kind": "cat", "lives": 9}}});
    let filter = only(with(
        json!({"parameters": [{"name": "filter", "in": "query", "content": {"application/json": {"schema": exampled}}}]}),
        whole,
    ));
    assert_eq!(filter.request["query"]["filter"], "{\"lives\":9}");
    // An example that names one of the mapping's keys keeps its own.
    let named = json!({"oneOf": [{"$ref": "#/components/schemas/Named"}],
        "discriminator": {"propertyName": "kind", "mapping": {"cat": "#/components/schemas/Named", "feline": "#/components/schemas/Named"}}});
    assert_eq!(
        json_body(named, None, schemas.clone()),
        json!({"kind": "feline", "name": "Milo"})
    );
    // `null` as the one part of an `allOf` is the value.
    let null = json!({"allOf": [{"$ref": "#/components/schemas/NullValue"}]});
    assert_eq!(json_body(null, None, schemas), json!(null));
}

#[test]
fn one_values_read_only_pass_does_not_cost_anothers() {
    // A parameter whose schema doubles at every level (two `allOf` parts to the same
    // schema), which sampling answers at once and the read-only pass cannot finish; and a
    // body whose example has a read-only field in a dictionary entry. The parameter's pass
    // is cut short and said so; the body is cleaned all the same.
    let mut schemas = serde_json::Map::new();
    schemas.insert("S0".into(), json!({"type": "string", "example": "x"}));
    for level in 1..=20 {
        let previous = json!({"$ref": format!("#/components/schemas/S{}", level - 1)});
        schemas.insert(format!("S{level}"), json!({"allOf": [previous, previous]}));
    }
    let started = std::time::Instant::now();
    let op = only(with(
        json!({
            "parameters": [{"name": "q", "in": "query", "schema": {"$ref": "#/components/schemas/S20"}}],
            "requestBody": {"content": {"application/json": {
                "example": {"alice": {"id": 7, "name": "Ada"}},
                "schema": {"type": "object", "additionalProperties": {"type": "object", "properties": {"id": {"type": "integer", "readOnly": true}}}}
            }}}
        }),
        schemas.into(),
    ));
    assert!(started.elapsed().as_secs() < 10);
    assert_eq!(
        op.request["body"]["json"],
        json!({"alice": {"name": "Ada"}})
    );
    assert!(
        op.todo.iter().any(|todo| todo.contains("cut short")),
        "{:?}",
        op.todo
    );
    // A field an `anyOf` marks read-only is out, whichever keyword gave the sample.
    let both = json!({"oneOf": [{"type": "object"}, {"type": "array"}],
        "anyOf": [{"properties": {"id": {"type": "integer", "readOnly": true}}}]});
    assert_eq!(
        json_body(
            both.clone(),
            Some(json!({"id": 7, "name": "Ada"})),
            json!({})
        ),
        json!({"name": "Ada"})
    );
    let filter = only(with(
        json!({"parameters": [{"name": "filter", "in": "query", "content": {"application/json": {
        "example": {"id": 7, "name": "Ada"}, "schema": both}}}]}),
        json!({}),
    ));
    assert_eq!(filter.request["query"]["filter"], "{\"name\":\"Ada\"}");
}

#[test]
fn a_request_is_bounded_in_all_and_a_schemas_own_fields_come_first() {
    // Seven parameters that would each hold 80 MB of text: a text counts for its length,
    // and the request's values share one pool.
    let long = json!({"type": "array", "minItems": 20, "items": {"type": "array", "minItems": 20, "items":
        {"type": "array", "minItems": 20, "items": {"type": "string", "minLength": 10000}}}});
    let parameters: Vec<_> = (0..7)
        .map(|n| json!({"name": format!("p{n}"), "in": "query", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Long"}}}}))
        .collect();
    let op = only(with(
        json!({"parameters": parameters}),
        json!({"Long": long}),
    ));
    assert!(
        op.request.to_string().len() < 8_000_000,
        "{}",
        op.request.to_string().len()
    );
    assert!(
        op.todo.iter().any(|todo| todo.contains("cut short")),
        "{:?}",
        op.todo
    );

    // Alternatives that cannot be walked to their end do not keep a schema's own fields
    // from being looked at: its read-only entries go, its file field is a file.
    let mut schemas = serde_json::Map::new();
    schemas.insert("S0".into(), json!({"type": "object"}));
    for level in 1..=17 {
        let previous = json!({"$ref": format!("#/components/schemas/S{}", level - 1)});
        schemas.insert(
            format!("S{level}"),
            json!({"oneOf": [previous], "anyOf": [previous]}),
        );
    }
    let root = |more: serde_json::Value| {
        let mut schema =
            json!({"oneOf": [{"type": "object"}], "anyOf": [{"$ref": "#/components/schemas/S17"}]});
        schema
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        schema
    };
    let dictionary = root(
        json!({"additionalProperties": {"type": "object", "properties": {"id": {"type": "integer", "readOnly": true}}}}),
    );
    let body = only(with(
        json!({"requestBody": {"content": {"application/json": {"example": {"alice": {"id": 7, "name": "Ada"}}, "schema": dictionary}}}}),
        schemas.clone().into(),
    ));
    assert_eq!(
        body.request["body"]["json"],
        json!({"alice": {"name": "Ada"}})
    );
    let upload =
        root(json!({"properties": {"attachment": {"type": "string", "format": "binary"}}}));
    let form = only(with(
        json!({"requestBody": {"content": {"multipart/form-data": {"example": {"attachment": "example"}, "schema": upload}}}}),
        schemas.into(),
    ));
    assert!(
        form.todo
            .iter()
            .any(|todo| todo.contains("add the file for attachment")),
        "{:?}",
        form.todo
    );
}

#[test]
fn made_up_field_names_count_for_their_length() {
    // An example too large to keep, and a schema whose fields have names of thousands of
    // characters: the sample made instead is bounded as well.
    let key = "k".repeat(4300);
    let leaf = json!({"type": "object", "properties": {key: {"type": "boolean"}}});
    let nested = json!({"type": "array", "minItems": 20, "items": {"type": "array", "minItems": 20, "items":
        {"type": "array", "minItems": 20, "items": leaf}}});
    let op = only(with(
        json!({"requestBody": {"content": {"application/json": {
            "example": "x".repeat(1_280_000),
            "schema": {"anyOf": [nested, {"type": "string"}]}
        }}}}),
        json!({}),
    ));
    assert!(
        op.request.to_string().len() < 4_000_000,
        "{}",
        op.request.to_string().len()
    );
    assert!(
        op.todo.iter().any(|todo| todo.contains("cut short")),
        "{:?}",
        op.todo
    );
}

#[test]
fn relative_servers_resolve_from_the_redirect_destination() {
    use bt_test_support::{HttpServer, Response};
    let server = HttpServer::start(|request| match request.target.as_str() {
        "/entry" => Response::ok("")
            .status(302)
            .header("Location", "/docs/spec/openapi.json"),
        "/docs/spec/openapi.json" => Response::json(
            &json!({
                "openapi": "3.0.3", "servers": [{"url": "v1"}],
                "paths": {
                    "/pets": {"get": {}},
                    "/users": {"get": {"servers": [{"url": "../admin"}]}}
                }
            })
            .to_string(),
        ),
        _ => Response::ok("").status(404),
    });
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let source = format!("{}/entry", server.base_url());
    let imported = bt_import::openapi::project::import(source.as_ref(), &project).unwrap();
    let modules: String = imported
        .modules
        .iter()
        .map(|path| fs::read_to_string(project.join(path)).unwrap())
        .collect();
    assert!(modules.contains(r#""/docs/spec/v1/pets""#), "{modules}");
    assert!(
        modules.contains(&format!("{}/docs/admin/users", server.base_url())),
        "{modules}"
    );
}

#[test]
fn swagger_with_a_host_inherits_the_retrieval_scheme() {
    let spec =
        json!({"swagger": "2.0", "host": "service.example:8080", "paths": {"/pets": {"get": {}}}});
    let converted = bt_import::openapi::convert_at(
        &spec.to_string(),
        "swagger.json",
        Some("http://docs.example/spec/swagger.json"),
    )
    .unwrap();
    assert_eq!(
        converted.server.as_deref(),
        Some("http://service.example:8080")
    );
}

#[test]
fn pasted_json_creates_or_extends_a_project_without_a_source_file() {
    use bt_import::openapi::project::import_pasted;
    let dir = bt_test_support::TestDir::new("openapi-pasted");
    let ask = bt_import::Traceparent::default;
    assert!(import_pasted("{", None, Some(&dir), ask).is_err());
    assert!(!dir.join("openapi-plan").exists());
    let updates = std::cell::RefCell::new(Vec::new());
    let first = bt_import::openapi::project::import_pasted_with_progress(
        &shop().to_string(),
        None,
        Some(&dir),
        ask,
        bt_import::ImportProgress(&|stage, done, total| {
            updates.borrow_mut().push((stage, done, total))
        }),
    )
    .unwrap();
    let total = first.modules.len();
    assert!(
        updates
            .borrow()
            .contains(&("Generating OpenAPI modules", total, total))
    );
    assert!(first.functions > 0);
    let initial = fs::read_to_string(&first.config).unwrap();
    assert!(import_pasted("{}", Some(&first.config), None, ask).is_err());
    assert_eq!(fs::read_to_string(&first.config).unwrap(), initial);
    let swagger = json!({"swagger":"2.0","paths":{"/health":{"get":{"operationId":"health"}}}});
    let second = import_pasted(&swagger.to_string(), Some(&first.config), None, ask).unwrap();
    assert_ne!(first.folder, second.folder);
    assert_eq!(second.functions, 1);
    bt_plan::typescript::prepare(&first.config).unwrap();
}
