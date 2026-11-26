//! Just enough of Java object serialization to read the `String[][]` in which NeoLoad stores
//! the values of a list variable: arrays, strings, nulls and back references.

#[derive(Clone)]
enum Value {
    Null,
    Text(String),
    Array(Vec<Value>),
    /// A class description: only its handle matters.
    Class,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    handles: Vec<Value>,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn u16(&mut self) -> Option<usize> {
        self.take(2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]) as usize)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Modified UTF-8, which differs from UTF-8 only for NUL and characters beyond the BMP.
    fn utf(&mut self, len: usize) -> Option<String> {
        self.take(len)
            .map(|b| String::from_utf8_lossy(b).replace("\u{c0}\u{80}", "\0"))
    }

    fn class_desc(&mut self, depth: usize) -> Option<()> {
        match self.byte()? {
            0x70 => Some(()),
            0x71 => self.u32().map(drop),
            0x72 => {
                let name = self.u16()?;
                self.take(name + 8)?;
                self.handles.push(Value::Class);
                self.byte()?;
                for _ in 0..self.u16()? {
                    let code = self.byte()?;
                    let field = self.u16()?;
                    self.take(field)?;
                    if matches!(code, b'[' | b'L') {
                        self.object(depth + 1)?;
                    }
                }
                // No annotation is expected: it ends at once.
                (self.byte()? == 0x78).then_some(())?;
                self.class_desc(depth + 1)
            }
            _ => None,
        }
    }

    fn object(&mut self, depth: usize) -> Option<Value> {
        if depth > 16 {
            return None;
        }
        match self.byte()? {
            0x70 => Some(Value::Null),
            0x71 => {
                let handle = self.u32()?.checked_sub(0x7e_0000)? as usize;
                self.handles.get(handle).cloned()
            }
            0x74 => {
                let len = self.u16()?;
                let text = Value::Text(self.utf(len)?);
                self.handles.push(text.clone());
                Some(text)
            }
            0x7c => {
                let len =
                    usize::try_from(u64::from_be_bytes(self.take(8)?.try_into().ok()?)).ok()?;
                let text = Value::Text(self.utf(len)?);
                self.handles.push(text.clone());
                Some(text)
            }
            0x75 => {
                self.class_desc(depth + 1)?;
                let handle = self.handles.len();
                self.handles.push(Value::Null);
                let size = self.u32()? as usize;
                if size > self.bytes.len() {
                    return None;
                }
                let items = (0..size)
                    .map(|_| self.object(depth + 1))
                    .collect::<Option<Vec<_>>>()?;
                let array = Value::Array(items);
                self.handles[handle] = array.clone();
                Some(array)
            }
            _ => None,
        }
    }
}

/// The rows of a serialized `String[][]`; a null cell is empty.
pub(super) fn string_table(bytes: &[u8]) -> Option<Vec<Vec<String>>> {
    let mut reader = Reader {
        bytes: bytes.strip_prefix(&[0xac, 0xed, 0x00, 0x05])?,
        at: 0,
        handles: Vec::new(),
    };
    let Value::Array(rows) = reader.object(0)? else {
        return None;
    };
    rows.into_iter()
        .map(|row| match row {
            Value::Array(cells) => Some(
                cells
                    .into_iter()
                    .map(|cell| match cell {
                        Value::Text(text) => text,
                        _ => String::new(),
                    })
                    .collect(),
            ),
            Value::Null => Some(Vec::new()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    #[test]
    fn a_neoload_list_variable_is_read() {
        // From a NeoLoad project: City, State, Zip.
        let bytes = base64::engine::general_purpose::STANDARD.decode("rO0ABXVyABRbW0xqYXZhLmxhbmcuU3RyaW5nOzJNCa2EMuRXAgAAeHAAAAAEdXIAE1tMamF2YS5sYW5nLlN0cmluZzut0lbn6R17RwIAAHhwAAAAA3QABkJvc3RvbnQAAk1BdAAFMDIxMzR1cQB+AAIAAAADdAALUmFuZG9tIExha2V0AAJXSXQABTUzMDc1dXEAfgACAAAAA3QADUJldmVybHkgSGlsbHN0AAJDQXQABTkwMjEwdXEAfgACAAAAA3QABEVjaG90AAJPUnQABTk3ODI2").unwrap();
        let rows = super::string_table(&bytes).unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0], ["Boston", "MA", "02134"]);
        assert_eq!(rows[3], ["Echo", "OR", "97826"]);
        assert!(super::string_table(&bytes[..40]).is_none());
        assert!(super::string_table(b"not java").is_none());
    }
}
