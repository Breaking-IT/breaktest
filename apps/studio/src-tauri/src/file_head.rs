//! The start of a project file, for what needs only its first lines: the explorer's preview of
//! a data file too large to edit, a CSV file's header and first rows. Only those bytes are read
//! and sent to the window, however large the file is.

use serde::Serialize;
use std::io::Read;

/// The first bytes of a file. When the file goes on, `text` ends after its last whole line
/// (within a line longer than the limit, at a whole character).
#[derive(Serialize, Debug, PartialEq)]
pub(crate) struct FileHead {
    text: String,
    /// The whole file's size in bytes.
    size: u64,
    /// Whether the file goes on after `text`.
    truncated: bool,
}

/// At most `max_bytes` of the file at `path`, from its start.
#[tauri::command]
pub(crate) fn read_file_head(path: String, max_bytes: u64) -> Result<FileHead, String> {
    let fail = |e: std::io::Error| format!("cannot read {path}: {e}");
    let mut file = std::fs::File::open(&path).map_err(fail)?;
    let size = file.metadata().map_err(fail)?.len();
    let mut bytes = Vec::with_capacity(size.min(max_bytes) as usize);
    file.by_ref()
        .take(max_bytes)
        .read_to_end(&mut bytes)
        .map_err(fail)?;
    // Asked of the file itself, not of its size: a file that grew meanwhile goes on as well.
    let truncated = file.read(&mut [0]).map_err(fail)? > 0;
    if truncated {
        if let Some(end) = bytes.iter().rposition(|&b| b == b'\n') {
            bytes.truncate(end + 1);
        } else if let Err(error) = std::str::from_utf8(&bytes) {
            // A character cut in two by the limit is left out; other bytes that are no UTF-8
            // fail below, as reading the whole file does.
            if error.error_len().is_none() {
                bytes.truncate(error.valid_up_to());
            }
        }
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("cannot read {path}: stream did not contain valid UTF-8"))?;
    Ok(FileHead {
        text,
        size,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(content: &[u8], max: u64) -> Result<FileHead, String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.csv");
        std::fs::write(&path, content).unwrap();
        read_file_head(path.to_string_lossy().into_owned(), max)
    }

    #[test]
    fn a_short_file_comes_whole() {
        let got = head(b"a,b\n1,2\n", 1024).unwrap();
        assert_eq!(
            got,
            FileHead {
                text: "a,b\n1,2\n".into(),
                size: 8,
                truncated: false
            }
        );
        // Exactly the limit is still the whole file.
        assert!(!head(b"a,b\n1,2\n", 8).unwrap().truncated);
    }

    #[test]
    fn a_long_file_ends_after_its_last_whole_line() {
        let got = head(b"id,name\n1,anna\n2,bob\n3,carla\n", 20).unwrap();
        assert_eq!(got.text, "id,name\n1,anna\n");
        assert_eq!(got.size, 29);
        assert!(got.truncated);
        // CRLF lines end after their `\n` as well.
        assert_eq!(head(b"a\r\nb\r\nc\r\n", 7).unwrap().text, "a\r\nb\r\n");
    }

    #[test]
    fn a_line_longer_than_the_limit_is_cut_at_a_whole_character() {
        // `é` is two bytes: a cut after its first one leaves it out.
        let got = head("aé b".as_bytes(), 2).unwrap();
        assert_eq!(got.text, "a");
        assert!(got.truncated);
        assert!(head(b"a\xff bc", 4).is_err());
    }

    #[test]
    fn a_missing_file_says_which() {
        let error = read_file_head("/nonexistent/data.csv".into(), 10).unwrap_err();
        assert!(error.contains("/nonexistent/data.csv"), "{error}");
    }
}
