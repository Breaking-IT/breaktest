//! Translate only known JMeter functions. Unknown calls stay visible and fail bt check.
use bt_plan::template::{self, Segment};
fn literal(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$' {
            match chars.peek() {
                Some('$') => {
                    chars.next();
                    out.push_str("$$$$");
                    continue;
                }
                Some('{') => {
                    out.push_str("$$");
                    continue;
                }
                _ => {}
            }
        }
        out.push(c);
    }
    out
}
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}
fn call(name: &str, args: &[String]) -> String {
    format!(
        "${{{name}({})}}",
        args.iter().map(|s| quote(s)).collect::<Vec<_>>().join(", ")
    )
}
fn mapped(name: &str, args: Vec<String>) -> Option<String> {
    let get = |i: usize| args.get(i).cloned().unwrap_or_default();
    let (native, mut values, store) = match name {
        "__UUID" if args.len() <= 1 => ("uuid", vec![], args.first().cloned()),
        "__Random" if (2..=3).contains(&args.len()) => {
            ("random", vec![get(0), get(1)], args.get(2).cloned())
        }
        "__RandomString" if (2..=3).contains(&args.len()) && !get(1).is_empty() => {
            ("randomString", vec![get(0), get(1)], args.get(2).cloned())
        }
        "__time" if args.len() <= 2 => ("time", vec![get(0)], args.get(1).cloned()),
        "__timeShift" if args.len() <= 5 && (get(3).is_empty() || get(3).starts_with("en")) => (
            "timeShift",
            vec![get(0), get(2), get(1)],
            args.get(4).cloned(),
        ),
        "__epochMilliSeconds" if args.len() <= 1 => ("epochMs", vec![], args.first().cloned()),
        "__P" if (1..=2).contains(&args.len()) => (
            "param",
            vec![get(0), args.get(1).cloned().unwrap_or_else(|| "1".into())],
            None,
        ),
        "__V" if (1..=2).contains(&args.len()) => (
            "var",
            vec![
                get(0),
                args.get(1)
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_else(|| get(0)),
            ],
            None,
        ),
        "__isVarDefined" if args.len() == 1 => ("defined", args, None),
        "__char" if !args.is_empty() => ("char", args, None),
        "__urlencode" | "__urldecode" | "__base64Encode" | "__base64Decode" | "__lowercase"
        | "__uppercase" | "__escapeHtml" | "__unescapeHtml"
            if (1..=2).contains(&args.len()) =>
        {
            let native = match name {
                "__urlencode" => "urlEncode",
                "__urldecode" => "urlDecode",
                "__base64Encode" => "base64",
                "__base64Decode" => "base64Decode",
                "__lowercase" => "lower",
                "__uppercase" => "upper",
                "__escapeHtml" => "escapeHtml",
                _ => "unescapeHtml",
            };
            (native, vec![get(0)], args.get(1).cloned())
        }
        "__strReplace" if (3..=4).contains(&args.len()) => (
            "replace",
            vec![get(0), get(1), get(2)],
            args.get(3).cloned(),
        ),
        "__substring" if (2..=4).contains(&args.len()) => {
            let mut values = vec![get(0), get(1)];
            if !get(2).is_empty() {
                values.push(get(2));
            }
            ("substring", values, args.get(3).cloned())
        }
        _ => return None,
    };
    // Empty format is the default millisecond clock; preserve explicit empty arguments elsewhere.
    if native == "time" && values[0].is_empty() {
        values.clear();
    }
    let value = call(native, &values);
    Some(match store.filter(|s| !s.is_empty()) {
        Some(name) => call("store", &[name, value]),
        None => value,
    })
}
fn segments(parts: Vec<Segment>) -> String {
    parts
        .into_iter()
        .map(|p| match p {
            Segment::Text(s) => literal(&s),
            Segment::Variable(s) if s == "__UUID" => call("uuid", &[]),
            Segment::Variable(s) => format!("${{{s}}}"),
            Segment::Expression(s) => format!("${{= {s}}}"),
            Segment::Call { name, arguments } => {
                let args = arguments.into_iter().map(segments).collect::<Vec<_>>();
                mapped(&name, args.clone()).unwrap_or_else(|| call(&name, &args))
            }
        })
        .collect()
}
pub(super) fn translate(raw: &str) -> String {
    static INDEX: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\$\{__jm__(.*?)__idx\}").unwrap());
    let raw = INDEX.replace_all(raw, |c: &regex::Captures| {
        format!("${{{}}}", super::loop_index(&c[1]))
    });
    let escaped = raw.replace("$$", "$$$$");
    template::parse(&escaped).map(segments).unwrap_or(escaped)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_conditions_translate_supported_jmeter_functions() {
        let (condition, review) = super::super::flow::condition("${__isVarDefined(token)}");
        assert!(!review);
        assert!(condition.contains("${defined("));
        assert!(bt_plan::condition::parse(&condition).is_some());
    }
    #[test]
    fn simple_groovy_conditions_become_native() {
        let condition = |raw: &str| super::super::flow::condition(raw);
        for (raw, native) in [
            (r#"${__groovy("${count}" != "0")}"#, r#""${count}" != "0""#),
            (
                r#"${__jexl3("${state}" == "done",)}"#,
                r#""${state}" == "done""#,
            ),
            (
                r#"${__groovy(vars.get('auth').equals('false'))}"#,
                "${auth} == 'false'",
            ),
            (r#"${__groovy(Integer.parseInt("${n}") < 60)}"#, "${n} < 60"),
            (
                r#"${__groovy(vars.get("balance")?.toInteger() < 30000)}"#,
                "${balance} < 30000",
            ),
            (
                r#"${__groovy(vars.get('docId')?.toLowerCase() != 'false')}"#,
                "${lower('${docId}')} != 'false'",
            ),
            (
                "${__groovy((Math.random() < 0.2) ? true : false,)}",
                "${random('1', '1000000')} <= 200000",
            ),
            (
                "${__groovy(java.util.concurrent.ThreadLocalRandom.current().nextDouble() < (60 / 100))}",
                "${random('1', '1000000')} <= 600000",
            ),
            (
                "${__groovy((Math.abs(new Random().nextInt() % 100) + 1) <= 40)}",
                "${random('1', '100')} <= 40",
            ),
        ] {
            let (converted, review) = condition(raw);
            assert_eq!((converted.as_str(), review), (native, false), "{raw}");
        }
        // Groovy compares quoted text as text; a plan compares numbers. Left for review.
        assert!(condition(r#"${__groovy("${t}" < "60")}"#).1);
        assert!(condition("${__groovy(def x = 1; x > 0)}").1);
    }

    #[test]
    fn nested_functions_and_output_variables() {
        for (source, native) in [
            ("${__UUID}", "uuid"),
            ("${__strReplace(${__UUID},-,,)}", "replace"),
            ("${__strReplace(a.b,.,-,saved)}", "store"),
            ("${__V(item_${i})}", "var"),
            ("${__P(users)}", "param"),
            ("${__char(13,10)}", "char"),
            ("${__Random(1,9,saved)}", "store"),
            ("${__timeShift(yyyy-MM-dd,,P2D,,)}", "timeShift"),
        ] {
            let t = translate(source);
            assert!(t.contains(&format!("${{{native}(")), "{t}");
            assert!(template::call_problems(&t).is_empty(), "{t}");
        }
        assert_eq!(translate("$.items[0].id"), "$.items[0].id");
        let raw = "hello $$ ${name}";
        assert_eq!(translate(raw), "hello $$$$ ${name}");
        assert!(!template::call_problems(&translate("${__unknown(1)}")).is_empty());
        assert!(template::parse(&translate("${__Random(1,${__char(57)},saved)}")).is_ok());
    }
}
