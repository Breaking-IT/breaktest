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
            .any(|n| n.contains("the document's server is https://api.shop.example")),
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
