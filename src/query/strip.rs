//! Streaming removal of base64 payloads (images, files) from one JSON record.
//!
//! Provider logs embed screenshots and file contents as base64 strings, which can push a single
//! line far above the record limit although no output ever shows them (images render as
//! `[image]`). The reader feeds every record through [`Base64Stripper`] so such payloads are
//! dropped before they are retained in memory (ADR 0009).

/// Payloads shorter than this are kept as they are.
pub const MIN_PAYLOAD_BYTES: u64 = 4096;

/// Counts of payloads removed from the records read.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Omitted {
    pub values: u64,
    pub bytes: u64,
}

impl Omitted {
    pub fn add(&mut self, other: Omitted) {
        self.values = self.values.saturating_add(other.values);
        self.bytes = self.bytes.saturating_add(other.bytes);
    }
}

/// Deeper nesting is passed through without removal for the rest of the record.
const MAX_DEPTH: usize = 256;
/// Longest object key that is compared (`data`, `base64`).
const KEY_CAP: usize = 8;
/// A data URL's `data:<type>;base64,` header must end within this many bytes.
const URL_HEADER_CAP: usize = 128;

#[derive(Debug, Clone, Copy)]
struct Frame {
    object: bool,
    /// The next string in this object is a key.
    expect_key: bool,
    /// The last key of this object is `data` or `base64`.
    keyed: bool,
}

/// Filters one record at a time. Call [`Base64Stripper::reset`] before each record.
///
/// A JSON string value is removed when its base64 part reaches [`MIN_PAYLOAD_BYTES`] and it is
/// either the value of a `data` / `base64` key made only of base64 characters, or a data URL
/// (`data:<type>;base64,...`, under any key; the header is kept). The value is replaced by
/// `[base64 omitted: N bytes]`, where N counts the removed raw JSON bytes.
#[derive(Debug, Default)]
pub struct Base64Stripper {
    stack: Vec<Frame>,
    disabled: bool,
    in_string: bool,
    is_key: bool,
    escape: bool,
    key: [u8; KEY_CAP],
    key_len: usize,
    key_long: bool,
    /// Index in `out` of the current value string's first content byte.
    value_start: usize,
    url_checking: bool,
    /// Index in `out` where the candidate payload starts; `None` = not a candidate.
    payload_start: Option<usize>,
    payload_len: u64,
    dropping: bool,
    dropped: u64,
    omitted: Omitted,
    conflict: bool,
}

/// Base64 alphabet (standard and URL-safe, with padding). `"` and `\` are not in it.
const BASE64: [bool; 256] = {
    let mut table = [false; 256];
    let mut byte = 0;
    while byte < 256 {
        let b = byte as u8;
        table[byte] = b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_');
        byte += 1;
    }
    table
};

fn is_base64(byte: u8) -> bool {
    BASE64[byte as usize]
}

/// Length of the leading run of base64 bytes.
fn base64_run(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .position(|b| !is_base64(*b))
        .unwrap_or(bytes.len())
}

impl Base64Stripper {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a new record.
    pub fn reset(&mut self) {
        let mut stack = std::mem::take(&mut self.stack);
        stack.clear();
        *self = Self {
            stack,
            ..Self::default()
        };
    }

    /// Feed the next raw bytes of the current record; retained bytes are appended to `out`.
    /// `out` must keep the bytes appended earlier for this record.
    pub fn push(&mut self, input: &[u8], out: &mut Vec<u8>) {
        let mut i = 0;
        while i < input.len() {
            if self.disabled {
                out.extend_from_slice(&input[i..]);
                return;
            }
            if !self.in_string {
                let byte = input[i];
                i += 1;
                out.push(byte);
                self.structural(byte, out);
                continue;
            }
            if self.dropping {
                i += self.drop_bytes(&input[i..], out);
                continue;
            }
            if !self.escape && !self.is_key && !self.url_checking {
                i += self.copy_segment(&input[i..], out);
                continue;
            }
            let byte = input[i];
            i += 1;
            self.string_byte(byte, out);
        }
    }

    /// Payloads removed from the current record.
    pub fn omitted(&self) -> Omitted {
        self.omitted
    }

    /// A payload was being removed when a non-base64 byte appeared: the retained bytes lost
    /// part of a value that was not base64 after all, so the caller must not use them.
    pub fn conflict(&self) -> bool {
        self.conflict
    }

    fn structural(&mut self, byte: u8, out: &[u8]) {
        match byte {
            b'"' => self.start_string(out),
            b'{' | b'[' => {
                if self.stack.len() >= MAX_DEPTH {
                    self.disabled = true;
                    return;
                }
                let object = byte == b'{';
                self.stack.push(Frame {
                    object,
                    expect_key: object,
                    keyed: false,
                });
            }
            b'}' | b']' => {
                self.stack.pop();
            }
            b',' => {
                if let Some(frame) = self.stack.last_mut() {
                    if frame.object {
                        frame.expect_key = true;
                        frame.keyed = false;
                    }
                }
            }
            b':' => {
                if let Some(frame) = self.stack.last_mut() {
                    if frame.object {
                        frame.expect_key = false;
                    }
                }
            }
            _ => {}
        }
    }

    fn start_string(&mut self, out: &[u8]) {
        let top = self.stack.last().copied();
        self.in_string = true;
        self.escape = false;
        self.is_key = top.is_some_and(|f| f.object && f.expect_key);
        if self.is_key {
            self.key_len = 0;
            self.key_long = false;
            return;
        }
        self.value_start = out.len();
        self.url_checking = true;
        self.payload_len = 0;
        self.payload_start = top
            .filter(|f| f.object && !f.expect_key && f.keyed)
            .map(|_| out.len());
    }

    fn end_string(&mut self) {
        self.in_string = false;
        self.escape = false;
        self.url_checking = false;
        self.payload_start = None;
        if self.is_key {
            let key = &self.key[..self.key_len];
            let keyed = !self.key_long && (key == b"data" || key == b"base64");
            if let Some(frame) = self.stack.last_mut() {
                frame.keyed = keyed;
            }
            self.is_key = false;
        }
    }

    /// One byte inside a retained string (keys, escapes, and data URL headers).
    fn string_byte(&mut self, byte: u8, out: &mut Vec<u8>) {
        out.push(byte);
        if self.escape {
            self.escape = false;
            if !self.is_key {
                if self.payload_start.is_some() {
                    if matches!(byte, b'/' | b'n' | b'r') {
                        self.payload_len += 1;
                    } else {
                        self.payload_start = None;
                    }
                }
                self.check_url(out);
                self.maybe_commit(out);
            }
            return;
        }
        match byte {
            b'"' => self.end_string(),
            b'\\' => {
                self.escape = true;
                if self.is_key {
                    self.key_long = true;
                    return;
                }
                if self.payload_start.is_some() {
                    self.payload_len += 1;
                }
                self.check_url(out);
                self.maybe_commit(out);
            }
            _ if self.is_key => {
                if self.key_len < KEY_CAP {
                    self.key[self.key_len] = byte;
                    self.key_len += 1;
                } else {
                    self.key_long = true;
                }
            }
            _ => {
                if self.payload_start.is_some() {
                    if is_base64(byte) {
                        self.payload_len += 1;
                    } else {
                        self.payload_start = None;
                    }
                }
                self.check_url(out);
                self.maybe_commit(out);
            }
        }
    }

    /// Track the `data:<type>;base64,` header of a value string.
    fn check_url(&mut self, out: &[u8]) {
        if !self.url_checking {
            return;
        }
        let content = &out[self.value_start..];
        if content.len() <= 5 {
            if !b"data:".starts_with(content) {
                self.url_checking = false;
            }
        } else if content.ends_with(b";base64,") {
            self.url_checking = false;
            self.payload_start = Some(out.len());
            self.payload_len = 0;
        } else if content.len() > URL_HEADER_CAP {
            self.url_checking = false;
        }
    }

    fn maybe_commit(&mut self, out: &mut Vec<u8>) {
        if let Some(start) = self.payload_start {
            if self.payload_len >= MIN_PAYLOAD_BYTES {
                out.truncate(start);
                self.dropping = true;
                self.dropped = self.payload_len;
                self.payload_start = None;
            }
        }
    }

    /// Bulk copy of a value string up to the next quote or backslash.
    fn copy_segment(&mut self, rest: &[u8], out: &mut Vec<u8>) -> usize {
        let n = rest
            .iter()
            .position(|b| *b == b'"' || *b == b'\\')
            .unwrap_or(rest.len());
        if n == 0 {
            self.string_byte(rest[0], out);
            return 1;
        }
        let segment = &rest[..n];
        if let Some(start) = self.payload_start {
            let valid = segment.iter().position(|b| !is_base64(*b)).unwrap_or(n);
            if self.payload_len + valid as u64 >= MIN_PAYLOAD_BYTES {
                // The threshold is reached inside this segment: drop it all from the start.
                out.truncate(start);
                self.dropping = true;
                self.dropped = self.payload_len + n as u64;
                self.payload_start = None;
                if valid < n {
                    self.conflict = true;
                }
                return n;
            }
            if valid < n {
                self.payload_start = None;
            } else {
                self.payload_len += n as u64;
            }
        }
        out.extend_from_slice(segment);
        n
    }

    /// Skip removed payload bytes up to the closing quote, checking they stay base64.
    fn drop_bytes(&mut self, rest: &[u8], out: &mut Vec<u8>) -> usize {
        if self.escape {
            self.escape = false;
            if !matches!(rest[0], b'/' | b'n' | b'r') {
                self.conflict = true;
            }
            self.dropped += 1;
            return 1;
        }
        // One pass: skip base64 runs; any other byte than `"` / `\` is a conflict.
        let mut n = 0;
        loop {
            n += base64_run(&rest[n..]);
            if n == rest.len() || rest[n] == b'"' || rest[n] == b'\\' {
                break;
            }
            self.conflict = true;
            n += 1;
        }
        self.dropped += n as u64;
        if n == rest.len() {
            return n;
        }
        if rest[n] == b'\\' {
            self.escape = true;
            self.dropped += 1;
            return n + 1;
        }
        out.extend_from_slice(format!("[base64 omitted: {} bytes]\"", self.dropped).as_bytes());
        self.omitted.values += 1;
        self.omitted.bytes += self.dropped;
        self.dropping = false;
        self.dropped = 0;
        self.end_string();
        n + 1
    }
}

/// Filter a whole in-memory record. Returns the retained bytes, the removed payloads and
/// whether the removal conflicted (see [`Base64Stripper::conflict`]).
pub fn strip(input: &[u8]) -> (Vec<u8>, Omitted, bool) {
    let mut stripper = Base64Stripper::new();
    let mut out = Vec::with_capacity(input.len().min(1 << 20));
    stripper.push(input, &mut out);
    (out, stripper.omitted(), stripper.conflict())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(len: usize) -> String {
        "QUJD".repeat(len / 4 + 1)[..len].to_string()
    }

    fn run(input: &str) -> (String, Omitted, bool) {
        let (out, omitted, conflict) = strip(input.as_bytes());
        (String::from_utf8(out).unwrap(), omitted, conflict)
    }

    fn parses(text: &str) {
        serde_json::from_str::<serde_json::Value>(text).expect("retained record is valid JSON");
    }

    #[test]
    fn keyed_payloads_are_replaced_and_siblings_kept() {
        let input = format!(
            r#"{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":"{}"}}}}"#,
            b64(5000)
        );
        let (out, omitted, conflict) = run(&input);
        assert_eq!(
            out,
            r#"{"type":"image","source":{"type":"base64","media_type":"image/png","data":"[base64 omitted: 5000 bytes]"}}"#
        );
        assert_eq!(
            omitted,
            Omitted {
                values: 1,
                bytes: 5000
            }
        );
        assert!(!conflict);
        parses(&out);

        let input = format!(
            r#"{{"toolUseResult":{{"file":{{"type":"image","base64":"{}","originalSize":123,"dimensions":{{"w":1}}}}}}}}"#,
            b64(4096)
        );
        let (out, omitted, _) = run(&input);
        assert_eq!(
            out,
            r#"{"toolUseResult":{"file":{"type":"image","base64":"[base64 omitted: 4096 bytes]","originalSize":123,"dimensions":{"w":1}}}}"#
        );
        assert_eq!(omitted.values, 1);
        parses(&out);
    }

    #[test]
    fn data_urls_keep_their_prefix_under_any_key() {
        let input = format!(
            r#"{{"output":[{{"type":"input_image","image_url":"data:image/png;base64,{}"}},"data:image/jpeg;base64,{}"]}}"#,
            b64(6000),
            b64(4100)
        );
        let (out, omitted, conflict) = run(&input);
        assert_eq!(
            out,
            r#"{"output":[{"type":"input_image","image_url":"data:image/png;base64,[base64 omitted: 6000 bytes]"},"data:image/jpeg;base64,[base64 omitted: 4100 bytes]"]}"#
        );
        assert_eq!(
            omitted,
            Omitted {
                values: 2,
                bytes: 10100
            }
        );
        assert!(!conflict);
        parses(&out);
    }

    #[test]
    fn short_text_and_unkeyed_values_are_kept() {
        for input in [
            format!(r#"{{"data":"{}"}}"#, b64(4095)),
            format!(r#"{{"text":"{}"}}"#, b64(9000)),
            format!(
                r#"{{"data":"{}"}}"#,
                "plain words, not base64. ".repeat(400)
            ),
            format!(
                r#"{{"source":{{"type":"text","media_type":"text/plain","data":"{}"}}}}"#,
                "line one\nline two ".repeat(500)
            ),
            format!(r#"{{"data":["{}"]}}"#, b64(5000)),
            format!(r#"{{"note":"data:text/plain,{}"}}"#, b64(5000)),
        ] {
            let (out, omitted, conflict) = run(&input);
            assert_eq!(out, input);
            assert_eq!(omitted, Omitted::default());
            assert!(!conflict);
        }
    }

    #[test]
    fn escaped_slashes_and_line_breaks_stay_base64() {
        let payload = format!("{}\\/{}\\n{}", b64(2000), b64(2000), b64(2000));
        let input = format!(r#"{{"data":"{payload}","k\"ey":"v"}}"#);
        let (out, omitted, conflict) = run(&input);
        assert_eq!(
            out,
            format!(
                r#"{{"data":"[base64 omitted: {} bytes]","k\"ey":"v"}}"#,
                payload.len()
            )
        );
        assert_eq!(omitted.values, 1);
        assert!(!conflict);
        parses(&out);
    }

    #[test]
    fn non_base64_after_removal_started_is_a_conflict() {
        let input = format!(r#"{{"data":"{} and then words"}}"#, b64(5000));
        let (_, _, conflict) = run(&input);
        assert!(conflict);
        let input = format!(r#"{{"data":"{}\"quoted\""}}"#, b64(5000));
        let (_, _, conflict) = run(&input);
        assert!(conflict);
    }

    #[test]
    fn deep_nesting_is_passed_through() {
        let input = format!(
            "{}{{\"data\":\"{}\"}}{}",
            "[".repeat(300),
            b64(5000),
            "]".repeat(300)
        );
        let (out, omitted, _) = run(&input);
        assert_eq!(out, input);
        assert_eq!(omitted, Omitted::default());
    }

    #[test]
    fn any_chunking_gives_the_same_result() {
        let input = format!(
            r#"{{"a":"x\"y","source":{{"data":"{}"}},"image_url":"data:image/png;base64,{}","b":[1,{{"base64":"{}"}}],"text":"tail"}}"#,
            b64(4500),
            b64(4200),
            b64(4097)
        );
        let (whole, omitted, conflict) = strip(input.as_bytes());
        assert_eq!(omitted.values, 3);
        assert!(!conflict);
        for chunk in [1usize, 2, 3, 7, 64, 4096] {
            let mut stripper = Base64Stripper::new();
            let mut out = Vec::new();
            for piece in input.as_bytes().chunks(chunk) {
                stripper.push(piece, &mut out);
            }
            assert_eq!(out, whole, "chunk size {chunk}");
            assert_eq!(stripper.omitted(), omitted);
        }
        let mut stripper = Base64Stripper::new();
        let mut out = Vec::new();
        stripper.push(input.as_bytes(), &mut out);
        stripper.reset();
        out.clear();
        stripper.push(br#"{"data":"short"}"#, &mut out);
        assert_eq!(out, br#"{"data":"short"}"#);
        assert_eq!(stripper.omitted(), Omitted::default());
    }
}
