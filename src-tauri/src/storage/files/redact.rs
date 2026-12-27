//! Take credentials and binary data out of a request before a copy is kept on disk. Only what looks like
//! a credential is removed. Messages, code and tool results stay in the copy.
use serde_json::Value;

const HIDDEN: &str = "[redacted]";
const BINARY: &str = "[binary omitted]";
/// Longer runs of encoded characters are pictures or other attachments.
const LONG: usize = 1024;

/// Whether this names a credential, in any of `api_key`, `api-key`, `apiKey` and `X-Api-Key`.
pub(crate) fn sensitive(name: &str) -> bool {
    const ENDS: [&str; 13] = [
        "apikey",
        "accesskey",
        "accesskeyid",
        "secretkey",
        "privatekey",
        "secret",
        "password",
        "passwd",
        "authorization",
        "cookie",
        "signature",
        "credential",
        "encryptedcontent",
    ];
    if name.len() > 64 {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let flat = lower.replace(['_', '-'], "");
    matches!(flat.as_str(), "token" | "sig")
        || lower.ends_with("_token")
        || lower.ends_with("-token")
        || name.ends_with("Token")
        || ENDS.iter().any(|end| flat.ends_with(end))
}

/// Well-known shapes of keys, wherever they appear.
fn key_like(word: &str) -> bool {
    const STARTS: [&str; 9] = [
        "sk-",
        "gho_",
        "ghp_",
        "ghs_",
        "ghu_",
        "github_pat_",
        "xox",
        "AIza",
        "AKIA",
    ];
    word.len() >= 16 && STARTS.iter().any(|start| word.starts_with(start))
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}
fn encoded(c: char) -> bool {
    word(c) || matches!(c, '+' | '/' | '=' | '.' | '~' | '%')
}
/// The start of `text` that has only such characters.
fn run(text: &str, on: impl Fn(char) -> bool) -> &str {
    &text[..text.find(|c| !on(c)).unwrap_or(text.len())]
}

/// The value after a sensitive name: how much of `rest` to keep before it, and how much to hide.
fn assigned(name: &str, rest: &str) -> Option<(usize, usize)> {
    let tail = rest
        .trim_start_matches('\\')
        .trim_start_matches(['"', '\'']);
    let tail = tail.trim_start_matches([' ', '\t']);
    let tail = tail
        .strip_prefix([':', '='])?
        .trim_start_matches([' ', '\t']);
    let open = tail.trim_start_matches('\\');
    if let Some(quote) = open
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))
    {
        let value = run(&open[1..], |c| c != quote && c != '\n').trim_end_matches('\\');
        return (!value.is_empty()).then_some((rest.len() - open.len() + 1, value.len()));
    }
    // `Authorization: Bearer x`: the word after the colon is not the secret.
    if name.to_ascii_lowercase().ends_with("authorization") {
        let kind = run(tail, word);
        let value = tail[kind.len()..].trim_start_matches(' ');
        let secret = run(value, encoded);
        if value.len() < tail.len() - kind.len() && secret.len() >= 6 {
            return Some((rest.len() - value.len(), secret.len()));
        }
    }
    let value = if name.to_ascii_lowercase().ends_with("cookie") {
        run(tail, |c| !matches!(c, '\n' | '\r' | '"' | '\''))
    } else {
        run(tail, encoded)
    };
    // Types and calls in ordinary source code are not values.
    let code = matches!(
        value,
        "string" | "String" | "number" | "boolean" | "undefined" | "Option"
    ) || tail[value.len()..].starts_with('(');
    (value.len() >= 6 && !code).then_some((rest.len() - tail.len(), value.len()))
}

/// `Bearer` and `Basic` also start ordinary phrases, so the value has to look generated.
fn scheme(name: &str, rest: &str) -> Option<(usize, usize)> {
    if !name.eq_ignore_ascii_case("bearer") && !name.eq_ignore_ascii_case("basic") {
        return None;
    }
    let tail = rest.trim_start_matches(' ');
    let value = run(tail, encoded);
    (tail.len() < rest.len()
        && value.len() >= 8
        && (value.len() >= 20 || value.contains(|c: char| c.is_ascii_digit() || c == '=')))
    .then_some((rest.len() - tail.len(), value.len()))
}

/// The user and password in `scheme://user:password@host`.
fn login(rest: &str) -> Option<(usize, usize)> {
    let tail = rest.strip_prefix("://")?;
    let host = run(tail, |c| {
        !c.is_whitespace() && !matches!(c, '/' | '"' | '\'' | '`' | '<' | '>')
    });
    let user = &host[..host.rfind('@')?];
    user.contains(':').then_some((3, user.len()))
}

/// Private keys in PEM form, up to the end of the text when the last line is missing.
fn pem(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("-----BEGIN ") {
        let (before, block) = rest.split_at(at);
        out.push_str(before);
        let title = block[11..].split("-----").next().unwrap_or_default();
        if title.len() > 64 || !title.contains("PRIVATE KEY") {
            out.push_str(&block[..11]);
            rest = &block[11..];
            continue;
        }
        out.push_str(HIDDEN);
        rest = block
            .split_once("-----END ")
            .and_then(|(_, last)| last.split_once("-----"))
            .map_or("", |(_, after)| after);
    }
    out + rest
}

pub(crate) fn text(source: &str) -> String {
    let source = &pem(source);
    let mut out = String::with_capacity(source.len());
    let (mut at, mut seen) = (0, 0);
    while let Some(c) = source[at..].chars().next() {
        let rest = &source[at..];
        // In escaped text the letter after a backslash does not start a word.
        if c == '\\' && rest[1..].starts_with(['n', 'r', 't']) {
            out.push_str(&rest[..2]);
            at += 2;
            continue;
        }
        if !word(c) {
            out.push(c);
            at += c.len_utf8();
            continue;
        }
        if at >= seen {
            let long = run(rest, encoded);
            seen = at + long.len();
            let digit = long.contains(|c: char| c.is_ascii_digit());
            let upper = long.contains(|c: char| c.is_ascii_uppercase());
            let jwt = long.starts_with("eyJ") && long.len() >= 40 && long.matches('.').count() > 1;
            if jwt || long.len() >= LONG && digit && upper {
                out.push_str(if jwt { HIDDEN } else { BINARY });
                at = seen;
                continue;
            }
        }
        let name = run(rest, word);
        at += name.len();
        if key_like(name) {
            out.push_str(HIDDEN);
            continue;
        }
        out.push_str(name);
        let rest = &source[at..];
        let found = sensitive(name)
            .then(|| assigned(name, rest))
            .flatten()
            .or_else(|| scheme(name, rest))
            .or_else(|| login(rest));
        if let Some((keep, hide)) = found {
            out.push_str(&rest[..keep]);
            out.push_str(HIDDEN);
            at += keep + hide;
        }
    }
    out
}

/// Every text in the request, and the whole value under a sensitive name.
pub(super) fn json(value: &mut Value) {
    match value {
        Value::String(source) => *source = text(source),
        Value::Array(items) => items.iter_mut().for_each(json),
        Value::Object(fields) => {
            for (name, value) in fields.iter_mut() {
                match value {
                    Value::String(source) if sensitive(name) && !source.is_empty() => {
                        *source = HIDDEN.into();
                    }
                    _ => json(value),
                }
            }
        }
        _ => {}
    }
}
