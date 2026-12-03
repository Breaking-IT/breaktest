//! `packages/breaktest/index.d.ts` is written by hand. These tests compare the names it declares
//! with the names the runtime has: the members of `vu`, of a response, and the exports of the
//! `breaktest` module. Only names are compared, not types, so the check is cheap and survives
//! reformatting: a method added to the runtime but not declared (or the other way round) fails.
//!
//! The runtime side is read from the sources that define it: `FlowVu` and `FlowResponse` in
//! `crates/bt-engine/src/script/prelude.js`, and the `__host` object that stands in for the
//! `breaktest` module in `crates/bt-plan/src/typescript.rs`. The globals (`hash`, `cookies`, ...)
//! are the `globalThis.X =` assignments of the prelude against the top-level `declare`s.
use std::collections::BTreeSet;

const DECLARATIONS: &str = include_str!("../../../packages/breaktest/index.d.ts");
/// Playwright's `expect`, declared in a file of its own of the same module.
const EXPECT_DECLARATIONS: &str = include_str!("../../../packages/breaktest/expect.d.ts");
const PRELUDE: &str = include_str!("../src/script/prelude.js");
const HOST: &str = include_str!("../../bt-plan/src/typescript.rs");

/// What `vu` has at runtime but `index.d.ts` does not declare. Each is deliberate; the test
/// fails when one starts being declared (remove it here) or stops existing at runtime.
const VU_UNDECLARED: &[(&str, &str)] = &[
    (
        "csv",
        "the target of the module-level `csv()`, which the compiler calls",
    ),
    ("fail", "internal: throws the message as an error"),
];

/// Globals the prelude defines that `index.d.ts` does not declare, because TypeScript's own
/// `lib.es*.d.ts` / `lib.dom.d.ts` already declare them (and the runtime follows those
/// declarations).
const GLOBALS_FROM_STANDARD_LIB: &[(&str, &str)] = &[
    ("atob", "lib.dom"),
    ("btoa", "lib.dom"),
    (
        "crypto",
        "lib.dom: randomUUID, getRandomValues, subtle.digest",
    ),
    ("console", "lib.dom; `logs` and `log` are declared here"),
    ("structuredClone", "lib.dom"),
    ("TextDecoder", "lib.dom"),
    ("TextEncoder", "lib.dom"),
    ("URL", "lib.dom"),
    ("URLSearchParams", "lib.dom"),
    (
        "vu",
        "imported from \"breaktest\"; flows do not use it as a global",
    ),
];

/// The data properties of a `vu`, set when it is made (`__flowVu`) or as an iteration starts
/// (`__flowStart`) rather than defined on `FlowVu`.
const VU_DATA: &[&str] = &[
    "id",
    "iteration",
    "slot",
    "slotIteration",
    "userStartedAt",
    "iterationStartedAt",
    "flow",
    "workload",
    "state",
    "vars",
];

fn names(items: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    items.into_iter().collect()
}

/// The lines between the line containing `opening` and the first line that is `closing`.
fn block<'a>(text: &'a str, opening: &str, closing: &str) -> Vec<&'a str> {
    let mut lines = text.lines();
    assert!(
        lines.any(|l| l.contains(opening)),
        "`{opening}` is not there any more"
    );
    let body: Vec<&str> = lines.take_while(|l| *l != closing).collect();
    assert!(!body.is_empty(), "`{opening}` has no members");
    body
}

fn identifier(text: &str) -> Option<String> {
    let name: String = text
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit())).then_some(name)
}

/// The member names written at exactly `indent` spaces in a declaration block: properties and
/// methods, not comments or the continuation of a member.
fn declared_members(body: &[&str], indent: usize) -> BTreeSet<String> {
    let pad = " ".repeat(indent);
    names(body.iter().filter_map(|line| {
        let rest = line.strip_prefix(&pad)?;
        if rest.starts_with([' ', '*', '/', '}', ']', ')']) {
            return None;
        }
        let rest = rest.strip_prefix("readonly ").unwrap_or(rest);
        let name = identifier(rest)?;
        // A member is followed by its type (`:`, `?:`), parameters (`(`) or type parameters.
        rest[name.len()..]
            .starts_with([':', '?', '(', '<'])
            .then_some(name)
    }))
}

/// The members of an object literal written at exactly `indent` spaces: methods (also `async`),
/// accessors, `name: value` pairs and shorthand names.
fn runtime_members(body: &[&str], indent: usize) -> BTreeSet<String> {
    let pad = " ".repeat(indent);
    names(body.iter().filter_map(|line| {
        let rest = line.strip_prefix(&pad)?;
        if rest.starts_with([' ', '/', '}', ')']) {
            return None;
        }
        let rest = rest.strip_prefix("async ").unwrap_or(rest);
        let rest = rest.strip_prefix("get ").unwrap_or(rest);
        let name = identifier(rest)?;
        rest[name.len()..]
            .starts_with(['(', ':', ','])
            .then_some(name)
    }))
}

fn show(names: &BTreeSet<String>) -> String {
    names.iter().cloned().collect::<Vec<_>>().join(", ")
}

#[test]
fn vu_members_declared_are_the_members_the_runtime_has() {
    let declared = declared_members(&block(DECLARATIONS, "export interface VU<", "    }"), 8);
    let mut runtime = runtime_members(&block(PRELUDE, "const FlowVu = freeze({", "});"), 4);
    runtime.extend(VU_DATA.iter().map(|n| n.to_string()));

    let undeclared: BTreeSet<String> = VU_UNDECLARED.iter().map(|(n, _)| n.to_string()).collect();
    let missing: BTreeSet<_> = runtime
        .difference(&declared)
        .filter(|n| !undeclared.contains(*n))
        .cloned()
        .collect();
    assert!(
        missing.is_empty(),
        "`vu` has {} at runtime, but index.d.ts does not declare them; declare them, or list \
         them in VU_UNDECLARED with the reason",
        show(&missing)
    );
    let unknown: BTreeSet<_> = declared.difference(&runtime).cloned().collect();
    assert!(
        unknown.is_empty(),
        "index.d.ts declares {} on `vu`, but the runtime has no such member",
        show(&unknown)
    );
    for (name, reason) in VU_UNDECLARED {
        assert!(
            runtime.contains(*name),
            "`vu.{name}` ({reason}) is gone from the runtime: remove it from VU_UNDECLARED"
        );
        assert!(
            !declared.contains(*name),
            "`vu.{name}` is declared now: remove it from VU_UNDECLARED"
        );
    }
}

#[test]
fn response_members_declared_are_the_members_the_runtime_has() {
    let mut declared = declared_members(
        &block(DECLARATIONS, "export interface Response<", "    }"),
        8,
    );
    // HTTP and UDP share a runtime prototype. HTTP adds request metadata to the base type.
    declared.extend(declared_members(
        &block(DECLARATIONS, "export interface HttpResponse<", "    }"),
        8,
    ));
    let runtime = runtime_members(&block(PRELUDE, "const FlowResponse=freeze({", "});"), 4);
    assert_eq!(
        show(&declared),
        show(&runtime),
        "index.d.ts (left) and the runtime (right) disagree on what a response has"
    );
}

#[test]
fn module_exports_declared_are_the_exports_the_runtime_has() {
    let declared = names(
        DECLARATIONS
            .lines()
            .chain(EXPECT_DECLARATIONS.lines())
            .filter_map(|line| {
                let rest = line.strip_prefix("    export ")?;
                let rest = ["function ", "class ", "const "]
                    .iter()
                    .find_map(|keyword| rest.strip_prefix(keyword))?;
                identifier(rest)
            }),
    );
    let runtime = runtime_members(&block(HOST, "const __host = Object.freeze({", "});"), 1);
    assert_eq!(
        show(&declared),
        show(&runtime),
        "index.d.ts (left) and the `breaktest` module the compiler provides (right) disagree on \
         the exports"
    );
}

/// The parsers above must find something: guards against a refactor that makes every comparison
/// trivially empty.
#[test]
fn the_parsers_find_the_known_names() {
    let vu = declared_members(&block(DECLARATIONS, "export interface VU<", "    }"), 8);
    for name in [
        "get",
        "post",
        "request",
        "transaction",
        "parallel",
        "wsConnect",
        "vars",
    ] {
        assert!(vu.contains(name), "{name} in {}", show(&vu));
    }
    let flow = runtime_members(&block(PRELUDE, "const FlowVu = freeze({", "});"), 4);
    for name in [
        "get",
        "post",
        "request",
        "transaction",
        "parallel",
        "wsConnect",
    ] {
        assert!(flow.contains(name), "{name} in {}", show(&flow));
    }
}

#[test]
fn globals_declared_are_the_globals_the_runtime_has() {
    const ASSIGNMENT: &str = "globalThis.";
    let runtime = names(PRELUDE.lines().filter_map(|line| {
        let name = identifier(line.strip_prefix(ASSIGNMENT)?)?;
        let after = line[ASSIGNMENT.len() + name.len()..].trim_start();
        (after.starts_with('=') && !after.starts_with("==") && !name.starts_with("__"))
            .then_some(name)
    }));
    let declared = names(DECLARATIONS.lines().filter_map(|line| {
        let rest = line.strip_prefix("declare ")?;
        let rest = ["function ", "const "]
            .iter()
            .find_map(|keyword| rest.strip_prefix(keyword))?;
        identifier(rest)
    }));
    let standard: BTreeSet<String> = GLOBALS_FROM_STANDARD_LIB
        .iter()
        .map(|(n, _)| n.to_string())
        .collect();
    for known in ["hash", "hmac", "cookies", "xml", "shared", "log"] {
        assert!(runtime.contains(known), "{known} in {}", show(&runtime));
    }

    let missing: BTreeSet<_> = runtime
        .difference(&declared)
        .filter(|n| !standard.contains(*n))
        .cloned()
        .collect();
    assert!(
        missing.is_empty(),
        "the runtime defines the globals {}, but index.d.ts does not declare them; declare them, \
         or list them in GLOBALS_FROM_STANDARD_LIB with the reason",
        show(&missing)
    );
    let unknown: BTreeSet<_> = declared.difference(&runtime).cloned().collect();
    assert!(
        unknown.is_empty(),
        "index.d.ts declares the globals {}, but the runtime does not define them",
        show(&unknown)
    );
    for (name, reason) in GLOBALS_FROM_STANDARD_LIB {
        assert!(
            *name == "vu" || runtime.contains(*name),
            "the global `{name}` ({reason}) is gone from the runtime: remove it from the list"
        );
        assert!(
            !declared.contains(*name),
            "the global `{name}` is declared in index.d.ts now: remove it from the list"
        );
    }
}
