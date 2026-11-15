//! `bt check` rules for the flows of a test: stages, order, start delay, rate limits.

use bt_plan::check;
use std::path::Path;

#[test]
fn workload_rules_point_at_the_mistake() {
    let loaded = check(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/plans/workload_rules.yaml"));
    let found: Vec<(&str, usize, String)> = loaded.diagnostics.iter().map(|d| (d.code, d.line, d.message.clone())).collect();
    for (code, line, words) in [
        ("rate", 8, "not a rate"),
        ("stages", 19, "`rate` belongs to the open model"),
        ("stages", 24, "a stage needs `users`"),
        ("workload", 27, "`rateScope` needs `maxRate`"),
        ("rate", 30, "not a rate"),
        ("stages", 35, "`users` belongs to the closed model"),
        ("stages", 36, "an open stage needs `rate`"),
        ("stages", 41, "never bring a user"),
        ("out-of-range", 45, "`loops` must be at least 1"),
        ("out-of-range", 46, "`duration` must be more than 0s"),
        ("out-of-range", 47, "`max` is below `min`"),
        ("stages-beyond-duration", 48, "never reached"),
        ("last-stage-hold", 51, "changes nothing"),
        ("pacing", 54, "need `max`"),
        ("sequence-single", 57, "changes nothing"),
    ] {
        assert!(found.iter().any(|(c, l, m)| *c == code && *l == line && m.contains(words)), "missing {code} at line {line} ({words}): {found:#?}");
    }
    // The well-formed flow entry and the per-user throttle add nothing else.
    assert_eq!(found.len(), 15, "{found:#?}");
}
