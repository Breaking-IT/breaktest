//! Percent decoding, in the two flavours that URLs need.
//!
//! In a URL component (a path segment, the user and password before an `@`) a `+` is a plain
//! character. In `application/x-www-form-urlencoded` text (a query string, a form body) it
//! stands for a space. Mixing them up turns `a+b` into `a b` in a path, or leaves `a+b`
//! undecoded in a form value.

/// Decodes `%XX` escapes of a URL component; `+` stays as it is. Malformed escapes are kept
/// as written, and bytes that are not UTF-8 after decoding become U+FFFD.
pub(crate) fn decode_component(text: &str) -> String {
    decode(text, false)
}

/// Decodes form-urlencoded text: `%XX` escapes, and `+` is a space. This is also what the
/// `urlDecode` function of the engine does, so recorded values and their templates agree.
pub(crate) fn decode_form(text: &str) -> String {
    decode(text, true)
}

fn decode(text: &str, plus_is_space: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = bytes
                .get(i + 1..i + 3)
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(if plus_is_space && bytes[i] == b'+' {
            b' '
        } else {
            bytes[i]
        });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_component_keeps_plus_and_decodes_escapes() {
        assert_eq!(decode_component("a+b%20c%2Bd"), "a+b c+d");
        assert_eq!(decode_component("p%40ss%3Aword"), "p@ss:word");
        assert_eq!(decode_component("caf%C3%A9"), "café");
    }

    #[test]
    fn form_text_turns_plus_into_space() {
        assert_eq!(decode_form("a+b%20c%2Bd"), "a b c+d");
        assert_eq!(decode_form("caf%C3%A9+au+lait"), "café au lait");
    }

    #[test]
    fn malformed_escapes_are_kept_in_both_flavours() {
        for decode in [decode_component, decode_form] {
            assert_eq!(decode("100%"), "100%");
            assert_eq!(decode("50%2"), "50%2");
            assert_eq!(decode("%zz%41"), "%zzA");
        }
    }

    #[test]
    fn an_escape_at_the_very_end_is_decoded() {
        assert_eq!(decode_component("x%41"), "xA");
        assert_eq!(decode_form("x%41"), "xA");
    }
}
