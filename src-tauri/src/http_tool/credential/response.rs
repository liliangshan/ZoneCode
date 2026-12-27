//! Only reconstructed fields leave this module. Never fall back to the ordinary HTTP decoder.
use super::super::RESPONSE_LIMIT;
use crate::storage::{credentials::unique_object, files::redact};
use aho_corasick::AhoCorasick;
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE},
};
use reqwest::header::HeaderMap;
use serde_json::{Value, json};
use zeroize::Zeroizing;

const HIDDEN: &str = "[redacted]";

/// Test whole leaves rather than replacing matches successively: overlapping secrets, including
/// short ones, must not leave a suffix behind. Too many patterns means status only.
#[derive(Default)]
pub(super) struct Echoes {
    injected: Option<AhoCorasick>,
    response_cookies: Option<AhoCorasick>,
    supplied: std::collections::HashSet<String>,
    supplied_unchecked: bool,
}

impl Echoes {
    pub(super) fn new(raw: &str, object: bool) -> Self {
        let mut patterns = Zeroizing::new(Vec::<String>::new());
        fn add(patterns: &mut Vec<String>, s: &str) {
            if s.is_empty() || patterns.len() > 4096 {
                return;
            }
            patterns.push(s.to_owned());
            let quoted = serde_json::to_string(s).expect("string");
            patterns.push(quoted[1..quoted.len() - 1].to_owned());
            for engine in [STANDARD, URL_SAFE] {
                patterns.push(engine.encode(s).trim_end_matches('=').to_owned());
            }
        }
        fn leaf(patterns: &mut Vec<String>, s: &str) {
            add(patterns, s);
            if let Some((_, bare)) = s.split_once(char::is_whitespace) {
                add(patterns, bare.trim());
            }
            // Cookie pairs and form bodies can also be echoed one field at a time.
            for pair in s.split([';', '&']) {
                if let Some((_, value)) = pair.split_once('=') {
                    add(patterns, value.trim());
                }
            }
        }
        fn walk(patterns: &mut Vec<String>, value: &Value) {
            match value {
                Value::String(s) => leaf(patterns, s),
                Value::Number(n) => add(patterns, &n.to_string()),
                Value::Object(map) => map.values().for_each(|v| walk(patterns, v)),
                Value::Array(items) => items.iter().for_each(|v| walk(patterns, v)),
                _ => {}
            }
        }
        if object {
            let Ok(value) = serde_json::from_str(raw) else {
                return Self::default();
            };
            walk(&mut patterns, &value);
            add(&mut patterns, raw);
        } else {
            leaf(&mut patterns, raw);
            // A JSON-looking raw string is still sent verbatim. Only echo matching also considers
            // the decoded values, in case the receiving API parses it and reflects individual fields.
            if let Ok(value) = serde_json::from_str::<Value>(raw) {
                walk(&mut patterns, &value);
            }
        }
        if patterns.len() > 4096 {
            return Self::default();
        }
        Self {
            injected: AhoCorasick::builder()
                .kind(Some(aho_corasick::AhoCorasickKind::ContiguousNFA))
                .build(patterns.iter())
                .ok(),
            ..Default::default()
        }
    }

    // Business data is not a trusted way to mint a token. Do not, however, redact generic
    // business data from normal results just because the caller supplied it in the request.
    pub(super) fn business_input(&mut self, args: &Value, target: &url::Url) {
        let mut words = Vec::new();
        fn collect(words: &mut Vec<String>, v: &Value) {
            if words.len() > 512 {
                return;
            }
            match v {
                Value::Object(o) => o.values().for_each(|v| collect(words, v)),
                Value::Array(a) => a.iter().for_each(|v| collect(words, v)),
                Value::String(s) if !s.is_empty() => words.push(s.clone()),
                Value::Number(n) => words.push(n.to_string()),
                _ => {}
            }
        }
        collect(&mut words, &args["options"]["headers"]);
        if let Some(raw) = args["options"]["body"].as_str().filter(|s| !s.is_empty()) {
            if raw.len() > 65536 {
                self.supplied_unchecked = true;
                return;
            }
            words.push(raw.to_owned());
            if let Ok(doc) = serde_json::from_str::<Value>(raw) {
                collect(&mut words, &doc);
            } else if raw.contains('=') {
                words.extend(
                    url::form_urlencoded::parse(raw.as_bytes())
                        .filter(|(_, v)| !v.is_empty())
                        .take(513)
                        .map(|(_, v)| v.into_owned()),
                );
            }
        }
        words.extend(
            target
                .query_pairs()
                .filter(|(_, v)| !v.is_empty())
                .take(513)
                .map(|(_, v)| v.into_owned()),
        );
        if words.len() > 512 {
            self.supplied_unchecked = true;
            return;
        }
        for word in words {
            for engine in [STANDARD, URL_SAFE] {
                self.supplied
                    .insert(engine.encode(&word).trim_end_matches('=').to_owned());
            }
            self.supplied.insert(word);
        }
    }

    pub(super) fn reflected(&self, s: &str) -> bool {
        if self.supplied_unchecked || self.matches(s, false) {
            return true;
        }
        if self.supplied.is_empty() {
            return false;
        }
        let supplied = |text: &str| {
            self.supplied.contains(text) || self.supplied.contains(text.trim_end_matches('='))
        };
        let check = |text: &str| {
            supplied(text)
                || text
                    .split_once(char::is_whitespace)
                    .is_some_and(|(_, bare)| supplied(bare.trim()))
        };
        check(s)
            || s.contains(['%', '+'])
                && [s.to_owned(), s.replace('+', " ")].iter().any(|encoded| {
                    percent_encoding::percent_decode_str(encoded)
                        .decode_utf8()
                        .map_or(true, |decoded| check(&decoded))
                })
    }
    fn protect_cookies(&mut self, headers: &HeaderMap) -> Option<()> {
        let mut patterns = Zeroizing::new(Vec::new());
        for raw in headers.get_all("set-cookie") {
            let pair = raw.to_str().ok()?.split(';').next()?;
            let (_, value) = pair.split_once('=')?;
            let value = value.trim().trim_matches('"');
            if value.is_empty() {
                continue;
            }
            for s in [value, pair] {
                patterns.push(s.to_owned());
                for engine in [STANDARD, URL_SAFE] {
                    patterns.push(engine.encode(s).trim_end_matches('=').to_owned());
                }
            }
        }
        if !patterns.is_empty() {
            self.response_cookies = Some(AhoCorasick::new(patterns.iter()).ok()?);
        }
        Some(())
    }

    fn private(&self, s: &str) -> bool {
        self.matches(s, true)
    }

    fn matches(&self, s: &str, shapes: bool) -> bool {
        let Some(matcher) = &self.injected else {
            return true;
        };
        let unsafe_text = |text: &str| {
            matcher.is_match(text)
                || (shapes
                    && (self
                        .response_cookies
                        .as_ref()
                        .is_some_and(|m| m.is_match(text))
                        || redact::text(text) != text))
        };
        if unsafe_text(s) {
            return true;
        }
        if s.contains(['%', '+']) {
            for encoded in [s.to_owned(), s.replace('+', " ")] {
                if percent_encoding::percent_decode_str(&encoded)
                    .decode_utf8()
                    .map_or(true, |s| unsafe_text(&s) || s.contains('\\'))
                {
                    return true;
                }
            }
        }
        false
    }
}

pub(super) fn sensitive(name: &str) -> bool {
    let flat = name.to_ascii_lowercase().replace(['-', '_', '.'], "");
    redact::sensitive(name)
        || [
            "token",
            "secret",
            "cookie",
            "authorization",
            "password",
            "passwd",
            "apikey",
            "privatekey",
            "accesskey",
            "session",
            "credential",
            "signature",
            "csrf",
            "xsrf",
            "jwt",
            "refresh",
            "passphrase",
        ]
        .iter()
        .any(|part| flat.contains(part))
        || matches!(
            flat.as_str(),
            "auth"
                | "key"
                | "pwd"
                | "sid"
                | "otp"
                | "pin"
                | "codeverifier"
                | "setcookie"
                | "redirecturi"
                | "location"
        )
}

fn clean_value(value: &mut Value, echoes: &Echoes) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| {
                key.len() <= 128
                    && !key.contains(['\\', '%', '[', ']', '<', '>'])
                    && !echoes.private(key)
            });
            for (key, v) in map {
                if sensitive(key) {
                    *v = HIDDEN.into();
                } else {
                    clean_value(v, echoes);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| clean_value(v, echoes)),
        Value::String(s)
            if echoes.private(s)
                || s.contains(['<', '>', '\\'])
                || s.contains("://")
                || s.contains("[credential:")
                || s.split(|ch: char| !ch.is_alphanumeric()).any(|word| {
                    sensitive(word)
                        || word.eq_ignore_ascii_case("bearer")
                        || word.eq_ignore_ascii_case("basic")
                })
                || s.trim_start().starts_with(['{', '['])
                || s.len() > 4096
                || s.split_whitespace().any(|word| {
                    word.len() >= 32
                        && word
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._~+-/=".contains(&b))
                }) =>
        {
            *value = HIDDEN.into()
        }
        Value::Number(n) if echoes.private(&n.to_string()) => *value = HIDDEN.into(),
        _ => {}
    }
}

fn date(s: &str) -> Option<String> {
    // Only IMF-fixdate, with the weekday and calendar checked and the output rebuilt locally.
    let [day, d, m, y, clock, "GMT"]: [&str; 6] =
        s.split(' ').collect::<Vec<_>>().try_into().ok()?
    else {
        return None;
    };
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let ix = months.iter().position(|name| *name == m)?;
    let date = time::Date::from_calendar_date(
        y.parse().ok()?,
        ((ix + 1) as u8).try_into().ok()?,
        d.parse().ok()?,
    )
    .ok()?;
    let weekday = ["Mon,", "Tue,", "Wed,", "Thu,", "Fri,", "Sat,", "Sun,"]
        [date.weekday().number_days_from_monday() as usize];
    let [h, min, sec]: [&str; 3] = clock.split(':').collect::<Vec<_>>().try_into().ok()?;
    let t = time::Time::from_hms(h.parse().ok()?, min.parse().ok()?, sec.parse().ok()?).ok()?;
    let rebuilt = format!(
        "{weekday} {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        date.day(),
        months[ix],
        date.year(),
        t.hour(),
        t.minute(),
        t.second()
    );
    (day == weekday && s == rebuilt).then_some(rebuilt)
}

fn headers(source: &HeaderMap, echoes: &Echoes) -> (Value, &'static str) {
    let one = |key: &str| {
        let mut values = source.get_all(key).iter();
        let v = values.next()?.to_str().ok()?;
        values.next().is_none().then_some(v)
    };
    let kind = one("content-type").and_then(|s| s.parse::<mime::Mime>().ok());
    let media = match kind.as_ref().map(|m| m.essence_str()) {
        Some("application/json") => "application/json",
        Some("application/problem+json") => "application/problem+json",
        Some("text/plain") => "text/plain",
        Some("text/html") => "text/html",
        Some("application/pdf") => "application/pdf",
        Some("image/jpeg") => "image/jpeg",
        Some("image/png") => "image/png",
        Some("application/zip") => "application/zip",
        _ if kind
            .as_ref()
            .is_some_and(|m| m.type_() == mime::APPLICATION && m.suffix() == Some(mime::JSON)) =>
        {
            "application/json"
        }
        _ => "application/octet-stream",
    };
    let mut out = json!({});
    let seconds = |s: &str| s.parse::<u64>().ok().map(|n| n.to_string());
    for (key, value) in [
        ("content-type", Some(media.to_owned())),
        ("content-length", one("content-length").and_then(seconds)),
        ("date", one("date").and_then(date)),
        (
            "retry-after",
            one("retry-after").and_then(|s| seconds(s).or_else(|| date(s))),
        ),
    ] {
        if let Some(v) = value {
            out[key] = if echoes.private(&v) {
                HIDDEN.into()
            } else {
                Value::String(v)
            };
        }
    }
    (out, media)
}

fn issuance(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(name, v)| {
            let flat = name.to_ascii_lowercase().replace(['-', '_', '.'], "");
            matches!(
                flat.as_str(),
                "token"
                    | "accesstoken"
                    | "refreshtoken"
                    | "idtoken"
                    | "tokentype"
                    | "authorizationcode"
                    | "login"
                    | "signin"
                    | "expiresin"
            ) || issuance(v)
        }),
        Value::Array(items) => items.iter().any(issuance),
        _ => false,
    }
}

/// A suspected issuer, unknown format, or incomplete document cannot supply safe business data.
fn business(mut value: Value, echoes: &Echoes) -> Option<String> {
    echoes.injected.as_ref()?;
    let fields = value.as_object()?;
    if issuance(&value)
        || !fields.keys().any(|k| {
            matches!(
                k.as_str(),
                "data"
                    | "result"
                    | "items"
                    | "orders"
                    | "rows"
                    | "total"
                    | "count"
                    | "status"
                    | "ok"
                    | "success"
                    | "message"
                    | "error"
                    | "id"
                    | "name"
                    | "code"
            )
        })
    {
        return None;
    }
    clean_value(&mut value, echoes);
    let output = serde_json::to_string(&value).ok()?;
    (output.len() <= RESPONSE_LIMIT).then_some(output)
}

// The CLI counts UTF-16 units after the business document is escaped into the tool text.
// A persisted-output preview cannot prove delivery of the original text. Never truncate JSON.
fn inline(mut result: Value, withheld: bool) -> (String, bool) {
    if withheld {
        result["responseWithheld"] = true.into();
    }
    let text = result.to_string();
    if text.encode_utf16().take(50_001).count() <= 50_000 {
        return (text, withheld);
    }
    if let Some(map) = result.as_object_mut() {
        map.remove("body");
        map.remove("encoding");
    }
    result["responseWithheld"] = true.into();
    result["reason"] = "inlineLimit".into();
    (result.to_string(), true)
}

#[test]
fn inline_budget_includes_envelope_escaping_and_surrogate_pairs() {
    let envelope = |s: &str| json!({"status":200,"body":s,"encoding":"text"});
    let overhead = envelope("").to_string().len();
    let value = format!("{}\"😀", "a".repeat(50_000 - overhead - 4));
    let (exact, hidden) = inline(envelope(&value), false);
    assert!(!hidden && exact.encode_utf16().count() == 50_000);
    let (over, hidden) = inline(envelope(&(value + "b")), false);
    let v: Value = serde_json::from_str(&over).unwrap();
    assert!(
        hidden
            && v["responseWithheld"] == true
            && v["status"] == 200
            && v.get("body").is_none()
            && v.get("encoding").is_none()
    );
}

pub(super) async fn clean(
    mut response: reqwest::Response,
    mut echoes: Echoes,
    scope: &super::super::scope::Scope,
    deadline: tokio::time::Instant,
) -> super::Outcome {
    let received = crate::storage::credentials::cookie::now();
    let status = response.status();
    let cookies_checked = echoes.protect_cookies(response.headers()).is_some();
    let echoes = &echoes;
    let (headers, media) = headers(response.headers(), echoes);
    let mut result = json!({"status":status.as_u16(),"ok":status.is_success(),"headers":headers,
        "redirectCount":0,"redirectFollowed":false,"stage":"received","retryAutomatic":false});
    // Never echo the address, reason phrase, cookies, or a redirect's body/Location.
    let removals = super::candidates::deletions(response.headers(), response.url(), received);
    let mut batch = crate::storage::credentials::reference::Batch::with_removals(removals);
    let finish = |result: Value, withheld: bool, batch| {
        let (text, withheld) = inline(result, withheld);
        super::Outcome {
            result: json!({"isError":false,"content":[{"type":"text","text":text}]}),
            withheld,
            batch,
        }
    };
    if status.is_redirection() {
        result["redirectStopped"] = "credential".into();
        return finish(result, true, batch);
    }
    let issuer = response
        .url()
        .path_segments()
        .into_iter()
        .flatten()
        .any(|s| {
            let path = percent_encoding::percent_decode_str(s)
                .decode_utf8_lossy()
                .to_ascii_lowercase();
            [
                "login", "sign-in", "signin", "oauth", "token", "auth", "session", "refresh",
                "issue",
            ]
            .iter()
            .any(|hint| path.contains(hint))
        });
    if response
        .content_length()
        .is_some_and(|n| n > RESPONSE_LIMIT as u64)
        || response.headers().contains_key("content-encoding")
        || response.headers().contains_key("content-range")
        || status == reqwest::StatusCode::PARTIAL_CONTENT
    {
        return finish(result, true, batch);
    }
    let mut bytes = Zeroizing::new(Vec::new());
    loop {
        match tokio::time::timeout_at(deadline, response.chunk()).await {
            Ok(Ok(Some(chunk))) if chunk.len() <= RESPONSE_LIMIT - bytes.len() => {
                bytes.extend_from_slice(&chunk)
            }
            Ok(Ok(None)) => break,
            _ => return finish(result, true, batch),
        }
    }
    result["bytes"] = bytes.len().into();
    // Reject invalid JSON as a whole (including its cookies). No partial parse may issue a handle.
    let json = media.ends_with("json");
    let document = if json && !bytes.is_empty() {
        std::str::from_utf8(&bytes)
            .ok()
            .filter(|raw| unique_object(raw).is_ok())
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
    } else {
        None
    };
    if json && !bytes.is_empty() && document.is_none() {
        return finish(result, true, batch);
    }
    // A problem document, a download, duplicate media types or an empty JSON body is not
    // evidence of successful issuance, even when the server reports 200.
    let issuance_media = if let Some(raw) = response.headers().get("content-type") {
        media == "application/json"
            && document.is_some()
            && raw
                .to_str()
                .ok()
                .and_then(|s| s.parse::<mime::Mime>().ok())
                .is_some_and(|kind| {
                    kind.params()
                        .all(|(key, value)| key != mime::CHARSET || value == mime::UTF_8)
                })
    } else {
        bytes.is_empty()
    };
    if status.is_success()
        && !response.headers().contains_key("content-disposition")
        && issuance_media
    {
        let projection = super::candidates::collect(
            document.as_ref().unwrap_or(&Value::Null),
            response.headers(),
            response.url(),
            received,
            echoes,
            scope,
            &mut batch,
        );
        if let Some(projection) = projection {
            result["references"] = projection;
        }
    }
    if bytes.is_empty() {
        return finish(result, !batch.values.is_empty(), batch);
    }
    if !issuer
        && cookies_checked
        && !response.headers().contains_key("content-disposition")
        && json
        && let Some(body) = document.and_then(|doc| business(doc, echoes))
    {
        result["body"] = body.into();
        result["encoding"] = "text".into();
        return finish(result, false, batch);
    }
    finish(result, true, batch)
}
