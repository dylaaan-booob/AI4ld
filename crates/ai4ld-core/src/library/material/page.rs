use super::Kind;
use lol_html::{HtmlRewriter, MemorySettings, Settings, doc_text, element, end_tag};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek},
    sync::LazyLock,
};
use struson::reader::{JsonReader, JsonStreamReader, ReaderError, ReaderSettings, ValueType};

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
    ]).unwrap()
});

#[derive(PartialEq, Eq, Clone, Copy)]
enum Text {
    Login,
    Obstacle,
    Empty,
    Other,
}

impl Text {
    fn blocked(self) -> bool {
        matches!(self, Self::Login | Self::Obstacle)
    }
}

struct Label(StateID);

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
            _ => Text::Empty,
        }
    }
}

// Inspect the completed output. The caller can still parse the same response
// from byte zero without issuing a second request.
pub(super) fn blocked(file: &mut File, kind: Kind) -> io::Result<bool> {
    let mut reader = BufReader::new(&mut *file);
    if reader.fill_buf()?.starts_with(b"\xef\xbb\xbf") {
        reader.consume(3);
    }
    let result = loop {
        let bytes = reader.fill_buf()?;
        let skip = bytes.len() - bytes.trim_ascii_start().len();
        if skip == 0 {
            break match bytes.first() {
                Some(b'{') => match json(reader, kind) {
                    Ok(denied) => denied,
                    Err(e) if e.is_io() => return Err(io::Error::other(e)),
                    Err(_) => false, // e.g. JSON Lines is not a single error envelope
                },
                Some(b'<') => html(reader, kind)?,
                _ => false,
            };
        }
        reader.consume(skip);
    };
    file.rewind()?;
    Ok(result)
}

fn message(r: &mut impl JsonReader) -> Result<Text, ReaderError> {
    let position = r.current_position(false);
    let mut value = r.next_string_reader()?;
    let mut label = Label::new();
    let mut buf = [0; 8192];
    loop {
        let n = value.read(&mut buf).map_err(|e| {
            ReaderError::new(
                struson::reader::ReaderErrorKind::IoError(e),
                position.clone(),
            )
        })?;
        if n == 0 {
            return Ok(label.finish());
        }
        label.push(&buf[..n]);
    }
}

// Inspect only the error envelope. Skip datasets and descriptions in place,
// including values that precede the fields we need.
fn json(input: impl Read, kind: Kind) -> Result<bool, ReaderError> {
    let mut r = JsonStreamReader::new_custom(
        input,
        ReaderSettings {
            track_path: false,
            restrict_number_values: false,
            ..Default::default()
        },
    );
    let mut status = None;
    let mut error = None;
    let mut nested = false;
    let mut fields = 0;
    r.begin_object()?;
    while r.has_next()? {
        fields += 1;
        match r.next_name()? {
            "status" => status = r.next_number::<u16>()?.ok(),
            "error" => {
                nested = r.peek()? == ValueType::Object;
                if nested {
                    r.begin_object()?;
                    while r.has_next()? {
                        if r.next_name()? == "message" {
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
        Kind::Supplement if nested => failed && message.blocked(),
        Kind::Supplement => failed || (fields == 1 && message.blocked()),
    })
}

// Track the same regions as access/landing.js without retaining a DOM or
// assuming that the sign-in form precedes the article (or vice versa).
#[derive(Clone, Copy, Default)]
struct Region {
    navigation: bool,
    main: bool,
    controls: bool,
    heading: bool,
    form: bool,
    button: bool,
    hidden: bool,
}

fn html(mut input: impl BufRead, kind: Kind) -> io::Result<bool> {
    use std::{cell::Cell, rc::Rc};
    let region = Rc::new(Cell::new(Region::default()));
    let password = Cell::new(false);
    let submit = Cell::new(false);
    let mut has_password = false;
    let mut login = false;
    let denied = Cell::new(false);
    let mut content = false;
    let mut label = Label::new();
    let mut blocking_heading = false;
    let settings = Settings::new()
        // Bounds the parser's open-element stack and unfinished markup, not
        // the size of the response, scripts, styles or data tables.
        .with_memory_settings(MemorySettings::new().with_max_allowed_memory_usage(4 * 1024 * 1024))
        .append_element_content_handler(element!(
            "nav,aside,header,footer,main,article,[role=main],form,button,input,label,dialog,[aria-modal=true],h1,h2,title,script,style",
            |el| {
                let parent = region.get();
                let mut here = parent;
                match el.tag_name().as_str() {
                    "nav" | "aside" | "header" | "footer" => here.navigation = true,
                    "script" | "style" => here.hidden = true,
                    "title" | "h1" => here.heading = true,
                    "h2" | "dialog" | "label" => here.controls = true,
                    "form" => {
                        here.form = true;
                        password.set(false);
                        submit.set(false);
                    }
                    "button" | "input" if parent.form && !parent.navigation => {
                        let ty = el.get_attribute("type").unwrap_or_default();
                        if ty.eq_ignore_ascii_case("password") {
                            has_password = true;
                            password.set(true);
                        }
                        here.button = el.tag_name() == "button";
                        if (here.button || ty.eq_ignore_ascii_case("submit"))
                            && el.get_attribute("value").is_some_and(|s| {
                                let mut value = Label::new();
                                value.push(s.as_bytes());
                                value.finish().blocked()
                            }) {
                            submit.set(true);
                        }
                        denied.set(denied.get() || password.get() && submit.get());
                    }
                    "button" => here.controls = true,
                    _ => {}
                }
                here.main |= matches!(el.tag_name().as_str(), "main" | "article")
                    || el.get_attribute("role").as_deref() == Some("main");
                here.controls |= el.get_attribute("aria-modal").as_deref() == Some("true");
                if el.can_have_content() {
                    region.set(here);
                    let current = region.clone();
                    el.on_end_tag(end_tag!(move |_| {
                        current.set(parent);
                        Ok(())
                    }))?;
                }
                Ok(())
            }
        ))
        .append_document_content_handler(doc_text!(|chunk| {
            let area = region.get();
            if area.hidden || area.navigation || area.controls || (area.form && !area.button) {
                return Ok(());
            }
            label.push(chunk.as_str().as_bytes());
            if chunk.last_in_text_node() {
                let text = label.finish();
                if area.button {
                    if text.blocked() {
                        submit.set(true);
                        denied.set(denied.get() || password.get());
                    }
                } else {
                    login |= text == Text::Login;
                    if area.heading {
                        blocking_heading |= text.blocked();
                    } else {
                        content |= area.main && text == Text::Other;
                    }
                }
            }
            Ok(())
        }));
    let mut parser = HtmlRewriter::new(settings, |_: &[u8]| {});
    loop {
        let bytes = input.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        parser.write(bytes).map_err(io::Error::other)?;
        let len = bytes.len();
        input.consume(len);
    }
    parser.end().map_err(io::Error::other)?;
    Ok(match kind {
        Kind::Body => has_password && login && !content,
        Kind::Supplement => blocking_heading || !content && (denied.get() || has_password && login),
    })
}
