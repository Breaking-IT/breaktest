//! Lossless edits: splice only the selected scalar or complete block, never serialize a plan.
use saphyr::{LoadableYamlNode, MarkedYaml, YamlData};
use serde_json::Value;
use std::ops::Range;

fn byte(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map(|(i, _)| i)
        .unwrap_or(text.len())
}
fn tree(text: &str) -> Result<MarkedYaml<'_>, String> {
    let mut docs = MarkedYaml::load_from_str(text).map_err(|e| e.to_string())?;
    if docs.len() != 1 {
        return Err("Expected exactly one YAML document".into());
    }
    Ok(docs.remove(0))
}
fn locate<'a, 'b>(node: &'a MarkedYaml<'b>, path: &[String]) -> Result<&'a MarkedYaml<'b>, String> {
    let Some((key, rest)) = path.split_first() else {
        return Ok(node);
    };
    let child = match &node.data {
        YamlData::Mapping(m) => m
            .iter()
            .find(|(k, _)| k.data.as_str() == Some(key.as_str()))
            .map(|(_, v)| v),
        YamlData::Sequence(s) => key.parse::<usize>().ok().and_then(|i| s.get(i)),
        _ => None,
    }
    .ok_or_else(|| format!("Node does not exist: {}", path.join("/")))?;
    locate(child, rest)
}
pub fn get(text: &str, path: &[String]) -> Result<Value, String> {
    let source = bt_plan::source::Source::parse(text).map_err(|e| e.message)?;
    let mut node = &source.value;
    for k in path {
        node = if let Some(a) = node.as_array() {
            k.parse::<usize>().ok().and_then(|i| a.get(i))
        } else {
            node.get(k)
        }
        .ok_or("Node does not exist")?;
    }
    Ok(node.clone())
}
pub fn set(text: &str, path: &[String], value: &Value) -> Result<String, String> {
    let doc = tree(text)?;
    let n = locate(&doc, path)?;
    if matches!(n.data, YamlData::Mapping(_) | YamlData::Sequence(_)) {
        return Err("node_set edits scalar fields. Use node_add/remove/move for structure or plan_patch for an exact reviewed text replacement.".into());
    }
    let mut range = byte(text, n.span.start.index())..byte(text, n.span.end.index());
    let mut replacement = serde_json::to_string(value).map_err(|e| e.to_string())?;
    if let Some((last, parent_path)) = path.split_last() {
        let parent = locate(&doc, parent_path)?;
        if let YamlData::Mapping(m) = &parent.data {
            if let Some((key, _)) = m
                .iter()
                .find(|(k, _)| k.data.as_str() == Some(last.as_str()))
            {
                let key_end = byte(text, key.span.end.index());
                if let Some(colon) = text[key_end..].find(':') {
                    let after = key_end + colon + 1;
                    let header_end = text[after..].find('\n').map_or(text.len(), |i| after + i);
                    let header = &text[after..header_end];
                    if header.trim_start().starts_with(['|', '>']) {
                        range.start = after + header.len() - header.trim_start().len();
                        if let Some(comment) = header.find('#') {
                            replacement.push(' ');
                            replacement.push_str(&header[comment..]);
                        }
                        if text[..range.end].ends_with('\n') {
                            replacement.push('\n');
                        }
                    }
                }
            }
        }
    }
    let mut next = text.to_owned();
    next.replace_range(range, &replacement);
    tree(&next)?;
    Ok(next)
}
fn block(text: &str, path: &[String]) -> Result<(Range<usize>, usize), String> {
    if path.is_empty() {
        return Err("Cannot remove or move the document root".into());
    }
    let doc = tree(text)?;
    let n = locate(&doc, path)?;
    let parent = locate(&doc, &path[..path.len() - 1])?;
    let marker = match &parent.data {
        YamlData::Mapping(m) => m
            .iter()
            .find(|(k, _)| k.data.as_str() == Some(path.last().unwrap().as_str()))
            .map(|(k, _)| k.span.start)
            .ok_or("Missing mapping key")?,
        _ => n.span.start,
    };
    let start = byte(text, marker.index());
    let line = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &text[line..start];
    // Work on a mapping value's key or a sequence item, never part of a flow-style collection.
    if prefix.contains('{') || prefix.contains('[') || prefix.contains(',') {
        return Err(
            "Structural edits require block YAML; use plan_patch for flow-style nodes".into(),
        );
    }
    let indent = prefix.bytes().take_while(|b| *b == b' ').count();
    let mut end = byte(text, n.span.end.index());
    // Collection spans may end at the next sibling; trim whitespace belonging to that sibling.
    while end > line && text.as_bytes()[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    end = text[end..].find('\n').map_or(text.len(), |i| end + i + 1);
    Ok((line..end, indent))
}
pub fn remove(text: &str, path: &[String]) -> Result<String, String> {
    let (range, _) = block(text, path)?;
    let mut next = text.to_owned();
    next.replace_range(range, "");
    tree(&next)?;
    Ok(next)
}
pub fn add(
    text: &str,
    path: &[String],
    key: Option<&str>,
    value: &Value,
) -> Result<String, String> {
    let doc = tree(text)?;
    let n = locate(&doc, path)?;
    let current = get(text, path)?;
    let entry = match &n.data {
        YamlData::Sequence(_) => Value::Array(vec![value.clone()]),
        YamlData::Mapping(_) => {
            let key = key.ok_or("key is required for a mapping")?;
            if current.get(key).is_some() {
                return Err("Key already exists".into());
            }
            serde_json::json!({key:value})
        }
        _ => return Err("Destination must be a mapping or sequence".into()),
    };
    if current.as_array().is_some_and(|a| a.is_empty())
        || current.as_object().is_some_and(|a| a.is_empty())
    {
        let start = byte(text, n.span.start.index());
        let end = byte(text, n.span.end.index());
        let mut next = text.to_owned();
        next.replace_range(start..end, &entry.to_string());
        tree(&next)?;
        return Ok(next);
    }
    let start = byte(text, n.span.start.index());
    let line = text[..start].rfind('\n').map_or(0, |i| i + 1);
    if !text[line..start].trim().is_empty() {
        return Err("Destination must use block YAML; use plan_patch for flow-style nodes".into());
    }
    let indent = n.span.start.col();
    let (_, endindent) = block(text, path).unwrap_or((0..text.len(), 0));
    let _ = endindent;
    let mut end = byte(text, n.span.end.index());
    while end > start && text.as_bytes()[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    end = text[end..].find('\n').map_or(text.len(), |i| end + i + 1);
    let inserted = bt_plan::write::yaml(&entry)
        .lines()
        .map(|l| format!("{}{l}\n", " ".repeat(indent)))
        .collect::<String>();
    let mut next = text.to_owned();
    next.insert_str(
        end,
        &format!(
            "{}{}",
            if end > 0 && !text[..end].ends_with('\n') {
                "\n"
            } else {
                ""
            },
            inserted
        ),
    );
    tree(&next)?;
    Ok(next)
}
pub fn move_before(text: &str, path: &[String], before: &[String]) -> Result<String, String> {
    if path.len() != before.len()
        || path[..path.len().saturating_sub(1)] != before[..before.len().saturating_sub(1)]
    {
        return Err(
            "node_move currently requires sibling nodes; use plan_patch to move between containers"
                .into(),
        );
    }
    let (source, indent) = block(text, path)?;
    let (target, target_indent) = block(text, before)?;
    if source.contains(&target.start) || target.contains(&source.start) {
        return Err("Cannot move a node into itself or its descendants".into());
    }
    let moved = text[source.clone()]
        .lines()
        .map(|l| {
            if l.len() >= indent {
                format!("{}{}\n", " ".repeat(target_indent), &l[indent..])
            } else {
                "\n".into()
            }
        })
        .collect::<String>();
    let mut next = text.to_owned();
    next.replace_range(source.clone(), "");
    let at = if target.start >= source.end {
        target.start - source.len()
    } else {
        target.start
    };
    next.insert_str(at, &moved);
    tree(&next)?;
    Ok(next)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn scalar_keeps_unicode_comments() {
        let t = "# hé\na: café # note\nb: 2\n";
        assert_eq!(
            set(t, &["a".into()], &json!("tea")).unwrap(),
            "# hé\na: \"tea\" # note\nb: 2\n"
        );
    }
    #[test]
    fn nested_scalar() {
        let t = "flows:\n  shop:\n    steps:\n      - request:\n          path: /old # keep\n";
        let p = ["flows", "shop", "steps", "0", "request", "path"].map(str::to_string);
        assert!(
            set(t, &p, &json!("/new"))
                .unwrap()
                .contains("path: \"/new\" # keep")
        );
    }
    #[test]
    fn append_and_move() {
        let t = "items:\n  - one # first\n  - two\nother: yes # untouched\n";
        let p = vec!["items".into()];
        let n = add(t, &p, None, &json!("three")).unwrap();
        assert_eq!(get(&n, &p).unwrap(), json!(["one", "two", "three"]));
        let n = move_before(
            &n,
            &["items".into(), "2".into()],
            &["items".into(), "0".into()],
        )
        .unwrap();
        assert_eq!(get(&n, &p).unwrap(), json!(["three", "one", "two"]));
        assert!(n.contains("# first") && n.contains("# untouched"));
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;
    use serde_json::json;
    fn p(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }
    const PLAN: &str = "# document comment\nflows:\n  shop:\n    steps:\n      - request:\n          name: café\n          method: GET\n          path: /first # first path\n      - request:\n          name: second\n          method: POST\n          path: /second # second path\n  checkout:\n    steps:\n      - think: 1s\nprofiles:\n  local:\n    default: true # tail\n";
    #[test]
    fn remove_entire_request_preserves_following_request_and_flow() {
        let next = remove(PLAN, &p(&["flows", "shop", "steps", "0"])).unwrap();
        assert_eq!(
            get(&next, &p(&["flows", "shop", "steps"]))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            get(
                &next,
                &p(&["flows", "shop", "steps", "0", "request", "name"])
            )
            .unwrap(),
            json!("second")
        );
        assert_eq!(
            get(&next, &p(&["flows", "checkout"])).unwrap(),
            get(PLAN, &p(&["flows", "checkout"])).unwrap()
        );
        assert!(next.contains("path: /second # second path"));
        assert!(next.ends_with("    default: true # tail\n"));
    }
    #[test]
    fn remove_complete_flow_preserves_trailing_root_and_sibling() {
        let next = remove(PLAN, &p(&["flows", "shop"])).unwrap();
        assert!(get(&next, &p(&["flows", "shop"])).is_err());
        assert_eq!(
            get(&next, &p(&["flows", "checkout"])).unwrap(),
            get(PLAN, &p(&["flows", "checkout"])).unwrap()
        );
        assert_eq!(
            get(&next, &p(&["profiles"])).unwrap(),
            get(PLAN, &p(&["profiles"])).unwrap()
        );
        assert!(next.starts_with("# document comment\nflows:\n  checkout:"));
    }
    #[test]
    fn moving_adjacent_requests_both_directions_is_lossless() {
        let next = move_before(
            PLAN,
            &p(&["flows", "shop", "steps", "1"]),
            &p(&["flows", "shop", "steps", "0"]),
        )
        .unwrap();
        assert_eq!(
            get(
                &next,
                &p(&["flows", "shop", "steps", "0", "request", "name"])
            )
            .unwrap(),
            json!("second")
        );
        let restored = move_before(
            &next,
            &p(&["flows", "shop", "steps", "1"]),
            &p(&["flows", "shop", "steps", "0"]),
        )
        .unwrap();
        assert_eq!(restored, PLAN);
        // Moving the first node before its immediate successor is an exact no-op.
        assert_eq!(
            move_before(
                PLAN,
                &p(&["flows", "shop", "steps", "0"]),
                &p(&["flows", "shop", "steps", "1"])
            )
            .unwrap(),
            PLAN
        );
    }
    #[test]
    fn moving_complete_flows_keeps_trailing_root_mapping() {
        let next = move_before(PLAN, &p(&["flows", "checkout"]), &p(&["flows", "shop"])).unwrap();
        assert_eq!(
            get(&next, &p(&["flows"])).unwrap(),
            get(PLAN, &p(&["flows"])).unwrap()
        );
        assert!(next.starts_with("# document comment\nflows:\n  checkout:"));
        assert!(next.ends_with("    default: true # tail\n"));
    }
    #[test]
    fn scalar_block_replacement_does_not_consume_next_sibling() {
        let text = "# hé\nscript: |\n  const name = 'café';\n  // script comment\n  log.info(name);\nafter: yes # untouched\n";
        let next = set(text, &p(&["script"]), &json!("log.info('茶');")).unwrap();
        assert_eq!(
            get(&next, &p(&["script"])).unwrap(),
            json!("log.info('茶');")
        );
        assert_eq!(get(&next, &p(&["after"])).unwrap(), json!("yes"));
        assert!(next.starts_with("# hé\n"));
        assert!(next.ends_with("after: yes # untouched\n"));
    }
    #[test]
    fn block_scalar_moves_keep_content_and_comments_exactly() {
        let text = "steps:\n  - script: |\n      const value = '茶';\n      // # body comment\n      log.info(value);\n  - think: 1s # delay\ntail: café # keep\n";
        let next = move_before(text, &p(&["steps", "1"]), &p(&["steps", "0"])).unwrap();
        let restored = move_before(&next, &p(&["steps", "1"]), &p(&["steps", "0"])).unwrap();
        assert_eq!(restored, text);
    }
    #[test]
    fn inline_collections_are_rejected_for_structural_edits() {
        let text = "items: [{name: one}, {name: two}] # keep\ntail: true\n";
        assert!(remove(text, &p(&["items", "0"])).is_err());
        assert!(move_before(text, &p(&["items", "1"]), &p(&["items", "0"])).is_err());
        assert!(add(text, &p(&["items"]), None, &json!({"name":"three"})).is_err());
    }
    #[test]
    fn invalid_aliases_do_not_allow_edits() {
        let invalid = "a: *missing\nb: ok\n";
        assert!(set(invalid, &p(&["b"]), &json!("new")).is_err());
        assert!(remove(invalid, &p(&["b"])).is_err());
        let anchored = "base: &base\n  name: original\ncopy: *base\ntail: ok\n";
        assert!(
            remove(anchored, &p(&["base"])).is_err(),
            "must not leave dangling aliases"
        );
    }
}
