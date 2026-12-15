mod html;

use super::Kind;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek},
    os::unix::fs::FileExt,
    sync::LazyLock,
};
use struson::reader::{
    JsonReader, JsonStreamReader, ReaderError, ReaderErrorKind, ReaderSettings, ValueType,
};

use regex_automata::{
    Input,
    dfa::{Automaton, dense::DFA},
    util::primitives::StateID,
};

// One streaming matcher for short prompts in JSON messages and HTML. A
// partial match at the end of a chunk never decides the result.
static PROMPTS: LazyLock<DFA<Vec<u32>>> = LazyLock::new(|| {
    DFA::new_many(&[
        concat!(
            r"^\s*(?:(?:sign in|log in|login)(?: to (?:access|view|download) this (?:file|article))?|",
            r"authentication required|登录|统一身份认证)[.!?？… ]*\s*$"
        ),
        concat!(
            r"^\s*(?:(?:error )?[45][0-9]{2}[ :-]*)?(?:sign in|log in|login|authentication required|",
            r"verify (?:your identity|you are human|that you are human)|are you a robot|just a moment|",
            r"access denied|forbidden|unauthorized|(?:page )?not found|internal server error|service unavailable|",
            r"安全验证|登录|统一身份认证|访问被拒绝|人机验证)[.!?？… ]*(?:[|-] .+)?\s*$"
        ),
        r"^\s*$",
        r"^\s*welcome back[!. ]*\s*$",
    ]).unwrap()
});

#[derive(PartialEq, Eq, Clone, Copy)]
enum Text {
    Login,
    Obstacle,
    Empty,
    Welcome,
    Other,
}

impl Text {
    fn blocked(self) -> bool {
        matches!(self, Self::Login | Self::Obstacle)
    }
}

struct Label(StateID);
impl Default for Label {
    fn default() -> Self {
        Self::new()
    }
}

impl Label {
    fn new() -> Self {
        Self(PROMPTS.start_state_forward(&Input::new(b"")).unwrap())
    }

    fn push(&mut self, bytes: &[u8]) {
        for byte in bytes {
            if PROMPTS.is_dead_state(self.0) {
                break;
            }
            self.0 = PROMPTS.next_state(self.0, byte.to_ascii_lowercase());
        }
    }

    fn finish(&mut self) -> Text {
        let end = PROMPTS.next_eoi_state(self.0);
        *self = Self::new();
        if !PROMPTS.is_match_state(end) {
            return Text::Other;
        }
        match PROMPTS.match_pattern(end, 0).as_usize() {
            0 => Text::Login,
            1 => Text::Obstacle,
            2 => Text::Empty,
            _ => Text::Welcome,
        }
    }
}

// Inspect the completed output. The caller can still parse the same response
// from byte zero without issuing a second request.
pub(super) fn blocked(file: &mut File, kind: Kind, path: &std::path::Path) -> crate::Result<bool> {
    let read_error = |err| crate::Error::io(path, err);
    let mut reader = BufReader::new(&*file);
    if reader
        .fill_buf()
        .map_err(read_error)?
        .starts_with(b"\xef\xbb\xbf")
    {
        reader.consume(3);
    }
    let result = loop {
        let bytes = reader.fill_buf().map_err(read_error)?;
        let skip = bytes.len() - bytes.trim_ascii_start().len();
        if skip == 0 {
            break match bytes.first() {
                Some(b'{') => {
                    match json(reader.stream_position().map_err(read_error)?, reader, kind) {
                        Ok(denied) => denied,
                        Err(e) if e.is_io() => return Err(read_error(io::Error::other(e))),
                        Err(e)
                            if matches!(
                                e.kind(),
                                ReaderErrorKind::MaxNestingDepthExceeded { .. }
                            ) =>
                        {
                            return Err(crate::Error::new(
                                crate::ErrorKind::MaterialDownloadFailed,
                                "JSON 嵌套超出解析内存预算，无法核实响应",
                                path,
                            ));
                        }
                        Err(_) => false, // e.g. JSON Lines is not a single error envelope
                    }
                }
                Some(b'<') => html::blocked(reader, kind).map_err(read_error)?,
                _ => false,
            };
        }
        reader.consume(skip);
    };
    file.rewind().map_err(read_error)?;
    Ok(result)
}

fn message(r: &mut impl JsonReader) -> Result<Text, ReaderError> {
    let position = r.current_position(false);
    let mut value = r.next_string_reader()?;
    let mut label = Label::new();
    let mut buf = [0; 8192];
    loop {
        let n = value
            .read(&mut buf)
            .map_err(|e| ReaderError::new(ReaderErrorKind::IoError(e), position.clone()))?;
        if n == 0 {
            return Ok(label.finish());
        }
        label.push(&buf[..n]);
    }
}

// Inspect only the error envelope. Skip datasets and descriptions in place,
// including values that precede the fields we need.
fn json(base: u64, input: BufReader<&File>, kind: Kind) -> Result<bool, ReaderError> {
    let file = *input.get_ref();

    // Only the ASCII names below can affect the decision. Skip even
    // very large keys without allocating them, then decode plausible names
    // from their exact byte range (including JSON Unicode escapes).
    let name = |r: &mut JsonStreamReader<BufReader<&File>>| -> Result<String, ReaderError> {
        let start = r.current_position(false);
        let offset = start.data_pos.unwrap();
        r.skip_name()?;
        let len = (r.current_position(false).data_pos.unwrap() - offset) as usize;
        let mut raw = [0; 2 + 6 * "message".len()];
        if len > raw.len() {
            return Ok(String::new());
        }
        file.read_exact_at(&mut raw[..len], base + offset)
            .map_err(|e| ReaderError::new(ReaderErrorKind::IoError(e), start))?;
        Ok(serde_json::from_slice(&raw[..len]).unwrap_or_default())
    };

    let mut r = JsonStreamReader::new_custom(
        input,
        ReaderSettings {
            track_path: false,
            // Iterative parser, one stack entry per container. Bound
            // pathological nesting separately from file and field sizes.
            max_nesting_depth: Some(1024 * 1024),
            ..Default::default()
        },
    );
    let mut status = None;
    let mut error = None;
    let mut nested = false;
    let mut only_error = true;
    let mut dataset = false;
    r.begin_object()?;
    while r.has_next()? {
        let key = name(&mut r)?;
        only_error &= key == "error";
        match key.as_str() {
            "status" => status = Some(r.next_number_int::<u16>()?),
            "rows" | "data" if r.peek()? == ValueType::Array => {
                r.begin_array()?;
                dataset |= r.has_next()?;
                while r.has_next()? {
                    r.skip_value()?;
                }
                r.end_array()?;
            }
            "error" => {
                error = None;
                nested = r.peek()? == ValueType::Object;
                if nested {
                    r.begin_object()?;
                    while r.has_next()? {
                        if name(&mut r)? == "message" {
                            error = Some(message(&mut r)?);
                        } else {
                            r.skip_value()?;
                        }
                    }
                    r.end_object()?;
                } else {
                    error = Some(message(&mut r)?);
                }
            }
            _ => r.skip_value()?,
        }
    }
    r.end_object()?;
    r.consume_trailing_whitespace()?;
    let Some(message) = error else {
        return Ok(false);
    };
    let failed = matches!(status, Some(400..=599));
    Ok(match kind {
        Kind::Body => status == Some(401) && message == Text::Login,
        // A dataset can include a measured error and a numeric status.
        Kind::Supplement if nested || dataset => failed && message.blocked(),
        Kind::Supplement => failed || (only_error && message.blocked()),
    })
}
