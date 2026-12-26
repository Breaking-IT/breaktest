//! Merge dimensions outside the writer. Prepared requests share these immutable values.
use bt_sink::Labels;
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

pub fn resolve(
    base: Option<&Arc<Labels>>,
    tags: Option<&Value>,
    metadata: Option<&Value>,
) -> Result<Option<Arc<Labels>>, String> {
    if tags.is_none() && metadata.is_none() {
        return Ok(base.cloned());
    }
    let mut labels = Labels::default();
    for (field, values, output) in [
        ("tags", tags, &mut labels.tags),
        ("metadata", metadata, &mut labels.metadata),
    ] {
        let mut pairs = BTreeMap::new();
        if field == "tags"
            && let Some(base) = base
        {
            pairs.extend(base.tags.iter().cloned());
        }
        if let Some(values) = values {
            let object = values
                .as_object()
                .ok_or_else(|| format!("{field} must be an object"))?;
            for (key, value) in object {
                let key_ok = if field == "tags" {
                    bt_ingest::valid_tag_key(key)
                } else {
                    bt_ingest::valid_metadata_key(key)
                };
                if !key_ok {
                    return Err(format!("invalid or reserved key in {field}: {key}"));
                }
                let value = value
                    .as_str()
                    .filter(|s| s.len() <= bt_ingest::MAX_VALUE_BYTES)
                    .ok_or_else(|| format!("{field}.{key} must be a string of up to 1024 bytes"))?;
                pairs.insert(key.clone(), value.to_owned());
            }
        }
        if pairs.len() > bt_ingest::MAX_SET_WIDTH {
            return Err(format!("too many keys in {field}"));
        }
        output.extend(pairs);
    }
    Ok((!labels.tags.is_empty() || !labels.metadata.is_empty()).then(|| Arc::new(labels)))
}

#[test]
fn tags_are_ordered_and_reserved_keys_fail() {
    use serde_json::json;
    let a = resolve(None, Some(&json!({"z":"outer","a":"one"})), None).unwrap();
    let b = resolve(
        a.as_ref(),
        Some(&json!({"z":"inner"})),
        Some(&json!({"status":"ok"})),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        b.tags,
        vec![("a".into(), "one".into()), ("z".into(), "inner".into())]
    );
    assert_eq!(b.metadata[0].0, "status");
    for bad in [
        json!({"status":"oops"}),
        json!({"id":4}),
        json!({"v":"x".repeat(1025)}),
        json!([]),
    ] {
        assert!(resolve(None, Some(&bad), None).is_err());
    }
}
