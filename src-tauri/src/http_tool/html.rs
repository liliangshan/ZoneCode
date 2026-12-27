//! Readable text of a page. Only tokens are read: nothing runs and nothing else is loaded.
use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, StartTag, Tag, TagToken, Token, TokenSink, TokenSinkResult,
    Tokenizer, TokenizerOpts,
    states::{RawKind, Rawtext, Rcdata, ScriptData},
};
use std::{cell::RefCell, collections::HashMap};

fn mime(kind: &str) -> String {
    let name = kind.split(';').next().unwrap_or_default();
    name.trim().to_ascii_lowercase()
}

/// A stated type decides. Only without one is the start of the content looked at.
pub(super) fn is_html(kind: &str, body: &[u8]) -> bool {
    let name = mime(kind);
    if !name.is_empty() {
        return matches!(name.as_str(), "text/html" | "application/xhtml+xml");
    }
    let start = String::from_utf8_lossy(&body[..body.len().min(1024)]).to_ascii_lowercase();
    ["<!doctype html", "<html", "<head", "<body"]
        .iter()
        .any(|tag| {
            let rest = start.trim_start().strip_prefix(tag);
            rest.is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        })
}

pub(super) fn is_text(kind: &str) -> bool {
    let name = mime(kind);
    name.is_empty()
        || name.starts_with("text/")
        || ["json", "xml", "javascript", "x-www-form-urlencoded"]
            .iter()
            .any(|part| name.contains(part))
}

/// The header names the character set. Many older pages do so only in their own first lines.
pub(super) fn decode(body: &[u8], kind: &str, page: bool) -> String {
    let label = |text: &str| {
        let text = text.to_ascii_lowercase();
        let rest = text.split_once("charset")?.1.trim_start();
        let rest = rest.strip_prefix('=')?.trim_start();
        let rest = rest.trim_start_matches(['"', '\'']);
        let end = rest.find(|c: char| c.is_whitespace() || ";\"'/>".contains(c));
        encoding_rs::Encoding::for_label(&rest.as_bytes()[..end.unwrap_or(rest.len())])
    };
    let inside = || label(&String::from_utf8_lossy(&body[..body.len().min(1024)]));
    let encoding = label(kind)
        .or_else(|| page.then(inside).flatten())
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(body).0.into_owned()
}

#[derive(Default)]
pub(super) struct Page {
    pub text: String,
    pub title: String,
}

struct Frame {
    name: String,
    hidden: bool,
    pre: bool,
    title: bool,
}

#[derive(Default)]
struct Reader {
    page: Page,
    stack: Vec<Frame>,
    /// Open elements by name, so that a stray end tag costs no search.
    open: HashMap<String, usize>,
    space: bool,
}

fn ignored(name: &str) -> bool {
    matches!(
        name,
        "head"
            | "title"
            | "script"
            | "style"
            | "template"
            | "noscript"
            | "svg"
            | "canvas"
            | "iframe"
            | "object"
    )
}

#[rustfmt::skip]
fn block(name: &str) -> bool {
    matches!(name, "address" | "article" | "aside" | "blockquote" | "br" | "dd" | "div" | "dl" | "dt"
        | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "h1" | "h2" | "h3" | "h4" | "h5"
        | "h6" | "header" | "hr" | "li" | "main" | "nav" | "ol" | "p" | "pre" | "section" | "table"
        | "tr" | "ul")
}

#[rustfmt::skip]
fn void(name: &str) -> bool {
    matches!(name, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta"
        | "param" | "source" | "track" | "wbr")
}

/// HTML allows leaving out these end tags.
fn closes(name: &str, open: &str) -> bool {
    match open {
        "p" => block(name) && name != "br",
        "li" => name == "li",
        "dt" | "dd" => matches!(name, "dt" | "dd"),
        "td" | "th" => matches!(name, "td" | "th" | "tr" | "tbody" | "tfoot"),
        "tr" => matches!(name, "tr" | "tbody" | "tfoot"),
        "option" => matches!(name, "option" | "optgroup"),
        "head" => name == "body",
        _ => false,
    }
}

fn hidden(tag: &Tag) -> bool {
    tag.attrs.iter().any(|attr| match &*attr.name.local {
        "hidden" => true,
        "aria-hidden" => attr.value.eq_ignore_ascii_case("true"),
        "style" => attr.value.split(';').any(|rule| {
            let rule = rule.to_ascii_lowercase();
            let rule: String = rule.split_whitespace().collect();
            matches!(
                rule.trim_end_matches("!important"),
                "display:none" | "visibility:hidden"
            )
        }),
        _ => false,
    })
}

impl Reader {
    fn write(&mut self, text: &str, pre: bool) {
        let out = &mut self.page.text;
        if pre {
            self.space = false;
            out.push_str(text);
            return;
        }
        let blank = |c: char| matches!(c, '\t' | '\n' | '\r' | '\x0c' | ' ');
        self.space |= text.starts_with(blank);
        for word in text.split(blank).filter(|word| !word.is_empty()) {
            if self.space && !out.is_empty() && !out.ends_with(char::is_whitespace) {
                out.push(' ');
            }
            out.push_str(word);
            self.space = true;
        }
        self.space = text.ends_with(blank) || (self.space && text.trim_matches(blank).is_empty());
    }

    fn line(&mut self) {
        self.space = false;
        if !self.page.text.is_empty() && !self.page.text.ends_with('\n') {
            self.page.text.push('\n');
        }
    }

    fn start(&mut self, tag: &Tag) {
        let name = &*tag.name;
        while self.stack.last().is_some_and(|top| closes(name, &top.name)) {
            self.pop();
        }
        let top = self.stack.last();
        let concealed = hidden(tag);
        let frame = Frame {
            name: name.to_owned(),
            title: name == "title"
                && !concealed
                && self
                    .stack
                    .iter()
                    .all(|frame| matches!(frame.name.as_str(), "html" | "head")),
            hidden: concealed || ignored(name) || top.is_some_and(|top| top.hidden),
            pre: name == "pre" || top.is_some_and(|top| top.pre),
        };
        if !frame.hidden {
            if block(name) {
                self.line();
            }
            match name {
                "li" => self.write("- ", false),
                "td" | "th" => self.space = true,
                "img" => {
                    if let Some(alt) = tag.attrs.iter().find(|a| &*a.name.local == "alt") {
                        self.write(&alt.value, frame.pre);
                    }
                }
                _ => {}
            }
        }
        // `<svg/>` is complete. `<div/>` is not: browsers ignore the slash there.
        if !void(name) && !(tag.self_closing && name == "svg") {
            *self.open.entry(frame.name.clone()).or_default() += 1;
            self.stack.push(frame);
        }
    }

    fn pop(&mut self) {
        let Some(frame) = self.stack.pop() else {
            return;
        };
        if let Some(count) = self.open.get_mut(&frame.name) {
            *count -= 1;
        }
        if !frame.hidden {
            if block(&frame.name) {
                self.line();
            }
            self.space |= matches!(frame.name.as_str(), "td" | "th");
        }
    }

    fn end(&mut self, name: &str) {
        if self.open.get(name).is_none_or(|count| *count == 0) {
            return;
        }
        while let Some(top) = self.stack.last() {
            let found = top.name == name;
            self.pop();
            if found {
                return;
            }
        }
    }

    fn characters(&mut self, text: &str) {
        let (title, hidden, pre) = self.stack.last().map_or((false, false, false), |top| {
            (top.title, top.hidden, top.pre)
        });
        if title {
            self.page.title.push_str(text);
        } else if !hidden {
            self.write(text, pre);
        }
    }
}

struct Sink(RefCell<Reader>);

impl TokenSink for Sink {
    type Handle = ();
    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut reader = self.0.borrow_mut();
        match token {
            CharacterTokens(text) => reader.characters(&text),
            TagToken(tag) if tag.kind == StartTag => {
                reader.start(&tag);
                // Without this, markup inside a script would count as part of the page.
                let raw: Option<RawKind> = match &*tag.name {
                    "script" => Some(ScriptData),
                    "style" | "iframe" | "xmp" | "noembed" | "noframes" => Some(Rawtext),
                    "title" | "textarea" => Some(Rcdata),
                    _ => None,
                };
                if let Some(raw) = raw {
                    return TokenSinkResult::RawData(raw);
                }
            }
            TagToken(tag) => reader.end(&tag.name),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

pub(super) fn text(source: &str) -> Page {
    let input = BufferQueue::default();
    input.push_back(source.into());
    let tokens = Tokenizer::new(
        Sink(RefCell::new(Reader::default())),
        TokenizerOpts::default(),
    );
    // A sink that never pauses is fed once, except where a charset declaration interrupts it.
    while !input.is_empty() {
        let _ = tokens.feed(&input);
    }
    tokens.end();
    let page = tokens.sink.0.into_inner().page;
    Page {
        text: page.text.trim().to_owned(),
        title: page.title.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}
