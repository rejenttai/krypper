//! Decode only the user-facing string of a positively identified completion.
//! This is a transient projection, not a JSON repair path or action validator.
//! The original bounded assembler still owns the whole call and its outcome.

#[derive(Default)]
pub(super) struct ResultText {
    prefix: usize,
    escape: String,
    closed: bool,
    ended: bool,
    failed: bool,
}

impl ResultText {
    pub(super) fn push(&mut self, chunk: &str) -> Option<String> {
        if self.failed {
            return None;
        }
        let mut text = String::new();
        for ch in chunk.chars() {
            if !self.consume(ch, &mut text) {
                self.failed = true;
                return None;
            }
        }
        (!text.is_empty()).then_some(text)
    }

    fn consume(&mut self, ch: char, text: &mut String) -> bool {
        const PREFIX: &[u8] = b"{\"result\":\"";
        let whitespace = matches!(ch, ' ' | '\t' | '\n' | '\r');
        if self.prefix < PREFIX.len() {
            if whitespace && matches!(self.prefix, 0 | 1 | 9 | 10) {
                return true;
            }
            if ch != char::from(PREFIX[self.prefix]) {
                return false;
            }
            self.prefix += 1;
        } else if self.closed {
            if !whitespace {
                if self.ended || ch != '}' {
                    return false;
                }
                self.ended = true;
            }
        } else if !self.escape.is_empty() {
            // Keep at most one escape (or one UTF-16 surrogate pair).
            self.escape.push(ch);
            let n = self.escape.len();
            if self.escape.starts_with("\\u") && (n < 6 || (7..12).contains(&n)) {
                return true;
            }
            match serde_json::from_str::<String>(&format!("\"{}\"", self.escape)) {
                Ok(decoded) => {
                    text.push_str(&decoded);
                    self.escape.clear();
                }
                Err(_) if n == 6 && self.escape.starts_with("\\u") => {
                    return u16::from_str_radix(&self.escape[2..], 16)
                        .is_ok_and(|unit| (0xd800..=0xdbff).contains(&unit));
                }
                Err(_) => return false,
            }
        } else {
            match ch {
                '"' => self.closed = true,
                '\\' => self.escape.push(ch),
                ch if ch < ' ' => return false,
                ch => text.push(ch),
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::ResultText;

    #[test]
    fn split_completion_decodes_unicode_and_escapes_once() {
        let raw = r#" { "result" : "ไทย\n\uD83D\uDE80\"\\done" } "#;
        for (at, _) in raw.char_indices() {
            let mut projection = ResultText::default();
            let text: String = [&raw[..at], &raw[at..]]
                .into_iter()
                .filter_map(|part| projection.push(part))
                .collect();
            assert_eq!(text, "ไทย\n🚀\"\\done");
            assert!(projection.ended);
        }
    }

    #[test]
    fn reject_unrelated_or_ambiguous_objects_and_never_resume() {
        for raw in [
            r#"{"path":"private"}"#,
            r#"{"result":1}"#,
            r#"{"result":"a","result":"b"}"#,
            r#"{"result":"\uD800x"}"#,
            r#"{"result":"\q"}"#,
        ] {
            let mut projection = ResultText::default();
            assert_eq!(projection.push(raw), None);
            assert_eq!(projection.push(r#"{"result":"later"}"#), None);
        }
    }
}
