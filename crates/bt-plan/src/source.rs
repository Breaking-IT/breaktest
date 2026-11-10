//! YAML text to a JSON value plus the position of every node, so that messages about the
//! document can point at a line and column.

use saphyr::{LoadableYamlNode, MarkedYaml, Scalar, YamlData};
use serde_json::Value;
use std::collections::HashMap;

type Positions = HashMap<Vec<String>, (usize, usize)>;

pub struct Source {
    pub value: Value,
    positions: Positions,
}

pub struct SyntaxError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl Source {
    pub fn parse(text: &str) -> Result<Source, SyntaxError> {
        let docs = MarkedYaml::load_from_str(text).map_err(|e| SyntaxError {
            line: e.marker().line(),
            column: e.marker().col() + 1,
            message: e.info().to_owned(),
        })?;
        let mut positions = HashMap::new();
        let mut path = Vec::new();
        let value = match docs.first() {
            Some(doc) => convert(doc, &mut path, &mut positions)?,
            None => Value::Null,
        };
        Ok(Source { value, positions })
    }

    /// Position of the node at `path`, or of its nearest known parent.
    pub fn position(&self, path: &[String]) -> (usize, usize) {
        let mut path = path;
        loop {
            if let Some(found) = self.positions.get(path) {
                return *found;
            }
            match path.split_last() {
                Some((_, parent)) => path = parent,
                None => return (1, 1),
            }
        }
    }
}

fn convert(node: &MarkedYaml, path: &mut Vec<String>, positions: &mut Positions) -> Result<Value, SyntaxError> {
    let here = (node.span.start.line(), node.span.start.col() + 1);
    positions.entry(path.clone()).or_insert(here);
    Ok(match &node.data {
        YamlData::Value(scalar) => scalar_value(scalar),
        YamlData::Representation(text, _, _) => Value::String(text.to_string()),
        YamlData::Sequence(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                path.push(index.to_string());
                out.push(convert(item, path, positions)?);
                path.pop();
            }
            Value::Array(out)
        }
        YamlData::Mapping(map) => {
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                let name = match &key.data {
                    YamlData::Value(Scalar::String(s)) => s.to_string(),
                    YamlData::Value(other) => match scalar_value(other) {
                        Value::Null => "null".to_owned(),
                        v => v.to_string(),
                    },
                    YamlData::Representation(text, _, _) => text.to_string(),
                    _ => {
                        return Err(SyntaxError {
                            line: key.span.start.line(),
                            column: key.span.start.col() + 1,
                            message: "a key must be plain text".into(),
                        });
                    }
                };
                path.push(name.clone());
                // A mapping entry is reported at its key.
                positions.insert(path.clone(), (key.span.start.line(), key.span.start.col() + 1));
                let converted = convert(value, path, positions)?;
                path.pop();
                out.insert(name, converted);
            }
            Value::Object(out)
        }
        YamlData::Alias(_) => {
            return Err(SyntaxError { line: here.0, column: here.1, message: "YAML aliases (*name) are not supported in plans".into() });
        }
        _ => Value::Null,
    })
}

fn scalar_value(scalar: &Scalar) -> Value {
    match scalar {
        Scalar::Null => Value::Null,
        Scalar::Boolean(b) => Value::Bool(*b),
        Scalar::Integer(i) => Value::from(*i),
        Scalar::FloatingPoint(f) => serde_json::Number::from_f64(f.into_inner()).map(Value::Number).unwrap_or(Value::Null),
        Scalar::String(s) => Value::String(s.to_string()),
    }
}
