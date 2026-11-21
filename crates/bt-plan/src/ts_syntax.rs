//! Small pieces of TypeScript syntax that every code generator writes the same way: string
//! literals, identifiers and object keys. `bt-codegen` and the declaration files of
//! `typescript` both use them, so a name or text is written alike wherever it ends up.

/// `text` as a TypeScript string literal: double quotes, JSON escapes (valid TypeScript).
pub fn quote(text: &str) -> String {
    serde_json::to_string(text).expect("a string serializes")
}

/// Whether `name` can be written as a bare identifier: an ASCII letter, `_` or `$`, then
/// letters, digits, `_` or `$`. Reserved words are not checked here.
pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// `key` as an object literal writes it: bare when it is an identifier, quoted otherwise.
pub fn property(key: &str) -> String {
    if is_identifier(key) {
        key.to_owned()
    } else {
        quote(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_bare_only_when_they_are_identifiers() {
        assert_eq!(property("baseUrl"), "baseUrl");
        assert_eq!(property("$ref_1"), "$ref_1");
        assert_eq!(property("user-agent"), "\"user-agent\"");
        assert_eq!(property("1st"), "\"1st\"");
        assert_eq!(property(""), "\"\"");
        assert_eq!(quote("a\"b\n"), r#""a\"b\n""#);
        assert!(!is_identifier("a.b") && !is_identifier("é"));
    }
}
