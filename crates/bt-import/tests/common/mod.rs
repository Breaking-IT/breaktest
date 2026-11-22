//! What every import does with the plan a converter builds: read it as the import
//! representation, check its requests and print it as TypeScript.

/// The plan as the import representation, after checking that it reads, has no problem the
/// emitter would mark and prints.
#[allow(dead_code)]
pub fn imported(plan: &serde_json::Value) -> bt_codegen::ir::Plan {
    let ir = bt_codegen::ir::decode(plan).unwrap_or_else(|e| panic!("{e}\n{plan:#}"));
    assert_eq!(problems(plan), Vec::<String>::new(), "{plan:#}");
    ir
}

/// The TypeScript project file of the plan.
#[allow(dead_code)]
pub fn typescript(plan: &serde_json::Value) -> String {
    bt_codegen::emit(&imported(plan)).unwrap()
}

/// Why the plan does not read or print, and what the emitter's check finds in its requests:
/// nothing for a sound import.
#[allow(dead_code)]
pub fn problems(plan: &serde_json::Value) -> Vec<String> {
    let ir = match bt_codegen::ir::decode(plan) {
        Ok(ir) => ir,
        Err(error) => return vec![error.to_string()],
    };
    let mut found: Vec<String> = bt_codegen::ir::check(&ir)
        .into_iter()
        .map(|p| format!("{}: {}", p.path, p.message))
        .collect();
    if let Err(error) = bt_codegen::emit(&ir) {
        found.push(error.to_string());
    }
    found
}
