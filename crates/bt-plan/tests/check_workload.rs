//! `bt check` rules for workloads: stages, order, start delay, rate limits.

use bt_plan::check;
use std::path::Path;

#[test]
fn workload_rules_point_at_the_mistake() {
    let loaded = check(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/plans/workload_rules.yaml"));
    let found: Vec<(&str, usize, String)> = loaded.diagnostics.iter().map(|d| (d.code, d.line, d.message.clone())).collect();
    for (code, line, words) in [
        ("rate", 8, "not a rate"),
        ("workload", 16, "`stages` replace `users`"),
        ("stages", 18, "`rampTo`, `hold`"),
        ("stages", 19, "`for` belongs to `rate`"),
        ("stages", 23, "`rampTo` sets a number of users"),
        ("stages", 27, "never start a user"),
        ("workload", 33, "`rateScope` needs `maxRate`"),
        ("rate", 38, "not a rate"),
        ("stages", 42, "needs `for`"),
        ("workload", 44, "`stages` replace `duration`"),
        ("sequence-single", 47, "changes nothing"),
    ] {
        assert!(found.iter().any(|(c, l, m)| *c == code && *l == line && m.contains(words)), "missing {code} at line {line} ({words}): {found:#?}");
    }
    // The well-formed workload and the per-user throttle add nothing else.
    assert_eq!(found.len(), 11, "{found:#?}");
}
