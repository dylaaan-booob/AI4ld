// HTML5 tokenization decodes character references and handles raw script
// text. The emitter keeps no DOM, script, comment or attribute payload.
use super::{Kind, Label, Text};
use html5gum::{Emitter, IoReader, State, Tokenizer, naive_next_state};
use std::{
    convert::Infallible,
    io::{self, Read},
};

#[derive(Default)]
struct Form {
    password: bool,
    submit: bool,
}

#[derive(Default)]
struct Area {
    heading_blocked: bool,
    text: bool,
    heading: bool,
    figure: bool,
}

#[derive(Default)]
struct Page {
    tag: Tag,
    last: Vec<u8>,
    text: Label,
    heading: bool,
    button: bool,
    cell: bool,
    header: bool,
    auxiliary: usize,
    appendix: bool,
    ignored: usize,
    form: Option<Form>,
    // An article can be nested inside main. Closing one must not discard
    // the other's text or apply its heading to the next section.
    main: Option<Area>,
    article: Option<Area>,
    content: bool,
    login: bool,
    password: bool,
    denied: bool,
    login_form: bool,
}

pub(super) fn blocked(input: impl Read, kind: Kind) -> io::Result<bool> {
    let mut page = Page::default();
    Tokenizer::new_with_emitter(IoReader::new(input), &mut page).finish()?;
    page.finish_text();
    page.finish_form();
    let main = page.main.take();
    let article = page.article.take();
    page.finish_area(main);
    page.finish_area(article);
    Ok(match kind {
        Kind::Body => page.password && page.login && !page.content,
        Kind::Supplement => {
            page.denied
                || !page.content
                    && !page.appendix
                    && (page.login_form || page.password && page.login)
        }
    })
}

impl Page {
    fn finish_text(&mut self) {
        let text = self.text.finish();
        if self.button {
            if let Some(form) = &mut self.form {
                form.submit |= text.blocked();
            }
        } else if self.heading || (self.form.is_none() && !self.header && self.auxiliary == 0) {
            self.login |= text == Text::Login;
            if self.heading {
                self.denied |= text.blocked();
            }
            for area in [&mut self.main, &mut self.article].into_iter().flatten() {
                area.heading_blocked |= self.heading && text.blocked();
                area.heading |= self.heading && text == Text::Other;
                area.text |= !self.heading && text == Text::Other;
            }
            if self.cell && self.main.is_none() && self.article.is_none() && text == Text::Other {
                self.appendix = true;
            }
        }
    }

    fn finish_area(&mut self, area: Option<Area>) {
        if let Some(area) = area
            && !area.heading_blocked
        {
            self.content |= area.text;
            // An image alone may be a publisher logo. A separately titled
            // figure can be the entire appendix, even with no prose.
            self.appendix |= area.heading && area.figure;
        }
    }

    fn finish_form(&mut self) {
        if let Some(form) = self.form.take() {
            self.password |= form.password;
            self.login_form |= form.password && form.submit;
        }
    }

    fn observe(&mut self) {
        let end = self.tag.end;
        let name = self.tag.name.as_slice();
        if matches!(name, b"script" | b"style" | b"nav" | b"aside" | b"footer") {
            self.ignored = if end {
                self.ignored.saturating_sub(1)
            } else {
                self.ignored + 1
            };
            return;
        }
        if self.ignored > 0 {
            return;
        }
        // Combine inline descendants of a heading or submitter before
        // deciding whether the complete label is an obstacle.
        if self.heading && !matches!(name, b"h1" | b"title") || self.button && name != b"button" {
            return;
        }
        self.finish_text();
        match self.tag.name.as_slice() {
            b"h1" | b"title" => self.heading = !end,
            // Labels may wrap a real password input. Ignore their text, not
            // descendant form controls or headings.
            b"header" => self.header = !end,
            b"label" | b"dialog" | b"h2" => {
                self.auxiliary = if end {
                    self.auxiliary.saturating_sub(1)
                } else {
                    self.auxiliary + 1
                };
            }
            b"main" | b"article" => {
                let slot = if self.tag.name == b"article" {
                    &mut self.article
                } else {
                    &mut self.main
                };
                let previous = slot.take();
                if !end {
                    *slot = Some(Area::default());
                }
                self.finish_area(previous);
            }
            b"form" if !self.header => {
                self.finish_form();
                if !end {
                    self.form = Some(Form::default());
                }
            }
            b"button" | b"input" => {
                self.button = !end && self.tag.name == b"button";
                if let Some(form) = &mut self.form {
                    form.password |= self.tag.password;
                    form.submit |= (self.button || self.tag.submit) && self.tag.blocked_value;
                }
            }
            b"td" | b"th" => self.cell = !end,
            b"img" | b"figure" if !end && self.form.is_none() => {
                for area in [&mut self.main, &mut self.article].into_iter().flatten() {
                    area.figure = true;
                }
            }
            _ if self.tag.main => self.main = Some(Area::default()),
            _ => {}
        }
    }
}

// Retain only names and keywords small enough to equal one we inspect.
// A longer name must never be compared as a truncated prefix.
fn append(name: &mut Vec<u8>, bytes: &[u8]) {
    if name.len() <= b"plaintext".len() {
        name.extend(
            bytes
                .iter()
                .take(b"plaintext".len() + 1)
                .map(u8::to_ascii_lowercase),
        );
    }
}

#[derive(Default)]
struct Tag {
    name: Vec<u8>,
    end: bool,
    attr: Vec<u8>,
    keyword: Vec<u8>,
    value: Label,
    main: bool,
    password: bool,
    submit: bool,
    blocked_value: bool,
}

impl Tag {
    fn finish_attribute(&mut self) {
        match self.attr.as_slice() {
            b"type" => {
                self.password = self.keyword == b"password";
                self.submit = self.keyword == b"submit";
            }
            b"role" => self.main = self.keyword == b"main",
            b"value" => self.blocked_value = self.value.finish().blocked(),
            _ => {}
        }
        self.attr.clear();
        self.keyword.clear();
    }
}

impl Emitter for &mut Page {
    type Token = Infallible;
    fn emit_string(&mut self, bytes: &[u8]) {
        if self.ignored == 0 {
            self.text.push(bytes);
        }
    }
    fn init_start_tag(&mut self) {
        self.tag = Tag::default();
    }
    fn init_end_tag(&mut self) {
        self.tag = Tag {
            end: true,
            ..Tag::default()
        };
    }
    fn push_tag_name(&mut self, bytes: &[u8]) {
        append(&mut self.tag.name, bytes);
    }
    fn init_attribute(&mut self) {
        self.tag.finish_attribute();
    }
    fn push_attribute_name(&mut self, bytes: &[u8]) {
        append(&mut self.tag.attr, bytes);
    }
    fn push_attribute_value(&mut self, bytes: &[u8]) {
        match self.tag.attr.as_slice() {
            b"type" | b"role" => append(&mut self.tag.keyword, bytes),
            b"value" => self.tag.value.push(bytes),
            _ => {}
        }
    }
    fn emit_current_tag(&mut self) -> Option<State> {
        self.tag.finish_attribute();
        self.observe();
        if self.tag.end {
            return None;
        }
        self.last.clone_from(&self.tag.name);
        naive_next_state(&self.last)
    }
    fn set_last_start_tag(&mut self, name: Option<&[u8]>) {
        self.last.clear();
        append(&mut self.last, name.unwrap_or_default());
    }
    fn current_is_appropriate_end_tag_token(&mut self) -> bool {
        self.tag.end && self.tag.name == self.last
    }
    fn pop_token(&mut self) -> Option<Infallible> {
        None
    }
    fn should_emit_errors(&mut self) -> bool {
        false
    }
    fn emit_error(&mut self, _: html5gum::Error) {}
    fn emit_eof(&mut self) {}
    fn set_self_closing(&mut self) {}
    fn init_comment(&mut self) {}
    fn push_comment(&mut self, _: &[u8]) {}
    fn emit_current_comment(&mut self) {}
    fn init_doctype(&mut self) {}
    fn emit_current_doctype(&mut self) {}
    fn set_force_quirks(&mut self) {}
    fn push_doctype_name(&mut self, _: &[u8]) {}
    fn set_doctype_public_identifier(&mut self, _: &[u8]) {}
    fn set_doctype_system_identifier(&mut self, _: &[u8]) {}
    fn push_doctype_public_identifier(&mut self, _: &[u8]) {}
    fn push_doctype_system_identifier(&mut self, _: &[u8]) {}
    fn init_processing_instruction(&mut self) {}
    fn emit_current_processing_instruction(&mut self) {}
    fn push_processing_instruction_target(&mut self, _: &[u8]) {}
    fn push_processing_instruction_data(&mut self, _: &[u8]) {}
}
