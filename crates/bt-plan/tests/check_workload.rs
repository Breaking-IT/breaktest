//! `bt check` rules for the flows of a test: stages, order, start delay, rate limits.

use bt_plan::json::from_json_text;
use std::path::Path;

#[test]
fn workload_rules_point_at_the_mistake() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/plans/workload_rules.json");
    let loaded = from_json_text(&path, &std::fs::read_to_string(&path).unwrap());
    let found: Vec<(&str, String, String)> = loaded
        .diagnostics
        .iter()
        .map(|d| (d.code, d.path.clone(), d.message.clone()))
        .collect();
    for (code, path, words) in [
        ("rate", "flows.main.steps[1].throttle", "not a rate"),
        (
            "stages",
            "tests.wrong.flows[0].stages[1].rate",
            "`rate` belongs to the open model",
        ),
        (
            "stages",
            "tests.wrong.flows[1].stages[1]",
            "a stage needs `users`",
        ),
        (
            "workload",
            "tests.wrong.flows[2].rateScope",
            "`rateScope` needs `maxRate`",
        ),
        ("rate", "tests.wrong.flows[3].maxRate", "not a rate"),
        (
            "stages",
            "tests.wrong.flows[4].stages[0].users",
            "`users` belongs to the closed model",
        ),
        (
            "stages",
            "tests.wrong.flows[4].stages[1]",
            "an open stage needs `rate`",
        ),
        (
            "stages",
            "tests.wrong.flows[5].stages",
            "never bring a user",
        ),
        (
            "out-of-range",
            "tests.wrong.flows[6].loops",
            "`loops` must be at least 1",
        ),
        (
            "out-of-range",
            "tests.wrong.flows[6].duration",
            "`duration` must be more than 0s",
        ),
        (
            "out-of-range",
            "tests.wrong.flows[6].pacing.max",
            "`max` is below `min`",
        ),
        (
            "stages-beyond-duration",
            "tests.wrong.flows[6].stages",
            "never reached",
        ),
        (
            "last-stage-hold",
            "tests.wrong.flows[6].stages[2].hold",
            "changes nothing",
        ),
        ("pacing", "tests.wrong.flows[7].pacing", "need `max`"),
        ("sequence-single", "tests.single.order", "changes nothing"),
    ] {
        assert!(
            found
                .iter()
                .any(|(c, p, m)| *c == code && p == path && m.contains(words)),
            "missing {code} at {path} ({words}): {found:#?}"
        );
    }
    // The well-formed flow entry and the per-user throttle add nothing else.
    assert_eq!(found.len(), 15, "{found:#?}");
}

/// Checks a plan given as JSON text; returns (severity is error, code, path, message).
fn problems(plan: &str) -> Vec<(bool, &'static str, String, String)> {
    let loaded = from_json_text(Path::new("/tmp/bt-check-workload.json"), plan);
    loaded
        .diagnostics
        .iter()
        .map(|d| {
            (
                d.severity == bt_plan::Severity::Error,
                d.code,
                d.path.clone(),
                d.message.clone(),
            )
        })
        .collect()
}

#[test]
fn a_sequence_entry_that_never_ends_is_an_error() {
    // Entries 0 to 3 end on their own; 4 to 7 only end at the hard stop and would keep the
    // entries after them from ever starting. The last entry may run until the test stops.
    let found = problems(
        r#"
{
  "version": 3,
  "name": "Sequence",
  "profiles": {
    "local": {
      "http": {
        "baseUrl": "http://localhost"
      }
    }
  },
  "flows": {
    "main": {
      "steps": [
        {
          "request": {
            "path": "/"
          }
        }
      ]
    }
  },
  "tests": {
    "load": {
      "duration": "10m",
      "order": "sequence",
      "flows": [
        {
          "flow": "main",
          "name": "loops",
          "loops": 3
        },
        {
          "flow": "main",
          "name": "own-duration",
          "duration": "1m"
        },
        {
          "flow": "main",
          "name": "down",
          "stages": [
            {
              "users": 5,
              "ramp": "10s",
              "hold": "1m"
            },
            {
              "users": 0,
              "ramp": "10s"
            }
          ]
        },
        {
          "flow": "main",
          "name": "open-ends",
          "model": "open",
          "stages": [
            {
              "rate": 2,
              "ramp": "1m"
            },
            {
              "rate": 0
            }
          ]
        },
        {
          "flow": "main",
          "name": "one-user"
        },
        {
          "flow": "main",
          "name": "holds",
          "stages": [
            {
              "users": 5,
              "ramp": "10s"
            }
          ]
        },
        {
          "flow": "main",
          "name": "open-constant",
          "model": "open",
          "stages": [
            {
              "rate": 2,
              "ramp": "1m"
            }
          ]
        },
        {
          "flow": "main",
          "name": "open-ramps-up",
          "model": "open",
          "stages": [
            {
              "rate": 2,
              "rampTo": 0,
              "ramp": "1m"
            },
            {
              "rampTo": 1,
              "ramp": "1m"
            }
          ]
        },
        {
          "flow": "main",
          "name": "last"
        }
      ]
    }
  }
}
"#,
    );
    let mut never: Vec<&str> = found
        .iter()
        .filter(|(error, code, ..)| *error && *code == "sequence-never-ends")
        .map(|(_, _, path, _)| path.as_str())
        .collect();
    never.sort_unstable();
    assert_eq!(
        never,
        [
            "tests.load.flows[4]",
            "tests.load.flows[5]",
            "tests.load.flows[6]",
            "tests.load.flows[7]"
        ],
        "{found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|(_, _, path, message)| path == "tests.load.flows[6]"
                && message.contains("`open-constant` only ends when the test stops")
                && message.contains("rate of 0")),
        "{found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|(_, _, path, message)| path == "tests.load.flows[4]"
                && message.contains("`loops`")),
        "{found:#?}"
    );
    assert_eq!(found.len(), 4, "{found:#?}");
}

#[test]
fn max_users_of_zero_and_rates_that_are_not_finite_are_errors() {
    let found = problems(
        r#"
{
  "version": 3,
  "name": "Open",
  "profiles": {
    "local": {
      "http": {
        "baseUrl": "http://localhost"
      }
    }
  },
  "flows": {
    "main": {
      "steps": [
        {
          "request": {
            "path": "/"
          }
        }
      ]
    }
  },
  "tests": {
    "load": {
      "duration": "10m",
      "flows": [
        {
          "flow": "main",
          "name": "none",
          "model": "open",
          "stages": [
            {
              "rate": 2
            }
          ],
          "maxUsers": 0
        },
        {
          "flow": "main",
          "name": "word",
          "model": "open",
          "stages": [
            {
              "rate": "inf"
            }
          ]
        },
        {
          "flow": "main",
          "name": "unit",
          "model": "open",
          "stages": [
            {
              "rate": 1,
              "rampTo": "inf/s",
              "ramp": "1m"
            }
          ]
        },
        {
          "flow": "main",
          "name": "nan",
          "model": "open",
          "stages": [
            {
              "rate": "nan"
            }
          ]
        },
        {
          "flow": "main",
          "name": "limit",
          "maxRate": "inf/s"
        },
        {
          "flow": "main",
          "name": "fine",
          "model": "open",
          "stages": [
            {
              "rate": 2
            }
          ],
          "maxUsers": 1
        }
      ]
    }
  }
}
"#,
    );
    let mut errors: Vec<(&str, &str)> = found
        .iter()
        .filter(|(error, ..)| *error)
        .map(|(_, code, path, _)| (*code, path.as_str()))
        .collect();
    errors.sort_unstable();
    assert_eq!(
        errors,
        [
            ("out-of-range", "tests.load.flows[0].maxUsers"),
            ("rate", "tests.load.flows[1].stages[0].rate"),
            ("rate", "tests.load.flows[2].stages[0].rampTo"),
            ("rate", "tests.load.flows[3].stages[0].rate"),
            ("rate", "tests.load.flows[4].maxRate"),
        ],
        "{found:#?}"
    );
    assert!(
        found[0].3.contains("`maxUsers` must be at least 1"),
        "{found:#?}"
    );
    for text in ["inf", "+inf", "infinity", "nan", "inf/s", "nan/min", "-1"] {
        assert!(
            bt_plan::model::Rate::Text(text.into())
                .per_second()
                .is_err(),
            "{text}"
        );
    }
    assert!(
        bt_plan::model::Rate::PerSecond(f64::INFINITY)
            .per_second()
            .is_err()
    );
    assert!(
        bt_plan::duration::parse_rate("inf/s").is_err()
            && bt_plan::duration::parse_rate("nan/s").is_err()
    );
    assert_eq!(
        bt_plan::model::Rate::Text("6/min".into()).per_second(),
        Ok(0.1)
    );
}

#[test]
fn several_profiles_need_a_default_for_flows_without_one() {
    let plan = r#"
{
  "version": 3,
  "name": "Profiles",
  "profiles": {
    "local": {
      "DEFAULThttp": {
        "baseUrl": "http://localhost"
      }
    },
    "acceptance": {
      "http": {
        "baseUrl": "http://acceptance.example"
      }
    }
  },
  "flows": {
    "named": {
      "profile": "local",
      "steps": [
        {
          "request": {
            "path": "/"
          }
        }
      ]
    },
    "plain": {
      "steps": [
        {
          "request": {
            "path": "/"
          }
        }
      ]
    }
  },
  "tests": {
    "load": {
      "duration": "1m",
      "profile": "acceptance",
      "flows": [
        {
          "flow": "plain",
          "loops": 1
        }
      ]
    }
  }
}
"#;
    // The test names its profile, but a validation run of `plain` would have none.
    let found = problems(&plan.replace("DEFAULT", ""));
    let errors: Vec<(&str, &str)> = found
        .iter()
        .filter(|(error, ..)| *error)
        .map(|(_, code, path, _)| (*code, path.as_str()))
        .collect();
    assert_eq!(
        errors,
        [("no-default-profile", "flows.plain")],
        "{found:#?}"
    );
    assert!(
        found[0].3.contains("flow `plain` names no `profile`"),
        "{found:#?}"
    );
    // With a default profile there is nothing to say.
    assert_eq!(
        problems(&plan.replace("\"DEFAULThttp\"", "\"default\": true, \"http\"")),
        [],
        "default given"
    );
}

#[test]
fn end_if_failed_in_a_flow_that_stops_on_errors_is_a_warning() {
    let found = problems(
        r#"
{
  "version": 3,
  "name": "End if failed",
  "profiles": {
    "local": {
      "http": {
        "baseUrl": "http://localhost"
      }
    }
  },
  "shared": {
    "transactions": {
      "give-up": {
        "steps": [
          {
            "endIfFailed": "test"
          }
        ]
      },
      "plain": {
        "steps": [
          {
            "request": {
              "path": "/shared"
            }
          }
        ]
      }
    }
  },
  "flows": {
    "stops": {
      "steps": [
        {
          "request": {
            "path": "/"
          }
        },
        {
          "endIfFailed": "user"
        },
        {
          "transaction": {
            "name": "Nested",
            "steps": [
              {
                "request": {
                  "path": "/b"
                }
              },
              {
                "endIfFailed": "iteration"
              }
            ]
          }
        },
        {
          "call": "give-up"
        },
        {
          "call": "plain"
        }
      ]
    },
    "explicit": {
      "onError": "stop",
      "steps": [
        {
          "request": {
            "path": "/"
          }
        },
        {
          "endIfFailed": "test"
        }
      ]
    },
    "goes-on": {
      "onError": "continue",
      "steps": [
        {
          "request": {
            "path": "/"
          }
        },
        {
          "endIfFailed": "user"
        },
        {
          "call": "give-up"
        }
      ]
    }
  },
  "tests": {
    "load": {
      "duration": "1m",
      "flows": [
        {
          "flow": "stops",
          "loops": 1
        },
        {
          "flow": "explicit",
          "loops": 1
        },
        {
          "flow": "goes-on",
          "loops": 1
        }
      ]
    }
  }
}
"#,
    );
    let mut unreached: Vec<&str> = found
        .iter()
        .filter(|(error, code, ..)| !*error && *code == "end-if-failed-unreached")
        .map(|(_, _, path, _)| path.as_str())
        .collect();
    unreached.sort_unstable();
    assert_eq!(
        unreached,
        [
            "flows.explicit.steps[1].endIfFailed",
            "flows.stops.steps[1].endIfFailed",
            "flows.stops.steps[2].transaction.steps[1].endIfFailed",
            "flows.stops.steps[3].call"
        ],
        "{found:#?}"
    );
    assert!(
        found
            .iter()
            .all(|(_, _, _, message)| message.contains("`onError: continue`")),
        "{found:#?}"
    );
    assert_eq!(found.len(), 4, "{found:#?}");
}
