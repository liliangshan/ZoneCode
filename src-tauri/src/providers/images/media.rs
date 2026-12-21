//! Single-attempt Images JSON transport. Never publish provider diagnostics, remote URLs,
//! credentials or unchecked active content to a tool, project history or the webview.
use super::*;
use quick_xml::{Reader, events::Event};

pub(super) fn inline(fmt: &str, data: &[u8]) -> String {
    let mime = if fmt == "jpg" { "jpeg" } else { fmt };
    format!("data:image/{mime};base64,{}", STANDARD.encode(data))
}

// A deliberately static SVG subset. Display it as source, never as a document or inline HTML.
fn svg(data: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(data)
        .map_err(|_| BAD_IMAGE)?
        .trim_start_matches('\u{feff}')
        .trim();
    let mut reader = Reader::from_str(text);
    let mut depth = 0usize;
    let mut root = false;
    loop {
        let ev = reader.read_event().map_err(|_| BAD_IMAGE)?;
        let open = matches!(ev, Event::Start(_));
        match ev {
            Event::Start(e) | Event::Empty(e) => {
                let name = e.name();
                let tag = name.as_ref();
                if depth == 0 {
                    if root || tag != "svg" {
                        return Err(BAD_IMAGE);
                    }
                    root = true;
                }
                if !matches!(
                    tag,
                    "svg"
                        | "g"
                        | "path"
                        | "rect"
                        | "circle"
                        | "ellipse"
                        | "line"
                        | "polygon"
                        | "polyline"
                        | "text"
                        | "tspan"
                        | "title"
                        | "desc"
                        | "defs"
                        | "linearGradient"
                        | "radialGradient"
                        | "stop"
                        | "clipPath"
                        | "mask"
                        | "pattern"
                        | "marker"
                        | "symbol"
                        | "use"
                ) {
                    return Err(BAD_IMAGE);
                }
                for a in e.attributes() {
                    let a = a.map_err(|_| BAD_IMAGE)?;
                    let key = a.key.as_ref().to_ascii_lowercase();
                    let value = a.value.trim().to_ascii_lowercase();
                    if key.starts_with("on")
                        || key == "style"
                        || key == "xml:base"
                        || key.contains(':')
                            && !matches!(key.as_str(), "xmlns:xlink" | "xlink:href" | "xml:space")
                        || (key.ends_with("href") && !value.starts_with('#'))
                        || value.contains(['&', '\\'])
                        || value.contains("javascript:")
                        || value.contains("/*")
                        || (value.contains("url")
                            && !(value.starts_with("url(#")
                                && value.ends_with(')')
                                && value.matches('(').count() == 1))
                    {
                        return Err(BAD_IMAGE);
                    }
                }
                depth += usize::from(open);
                if depth > 128 {
                    return Err(BAD_IMAGE);
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or(BAD_IMAGE)?,
            Event::Text(t) if depth > 0 || t.as_ref().trim().is_empty() => {}
            Event::Decl(_) if !root => {}
            Event::Comment(_) => {}
            Event::GeneralRef(r)
                if depth > 0 && matches!(r.as_ref(), "amp" | "quot" | "apos" | "gt" | "lt") => {}
            Event::Eof if root && depth == 0 => return Ok(()),
            _ => return Err(BAD_IMAGE),
        }
    }
}
pub(super) fn verify(data: &[u8]) -> Result<&'static str> {
    if data.is_empty() || data.len() > MAX {
        return Err(BAD_IMAGE);
    }
    let fmt = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if data.starts_with(&[255, 216, 255]) {
        "jpg"
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        "gif"
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        "webp"
    } else {
        svg(data)?;
        return Ok("svg");
    };
    crate::runtime::attachments::check_limited(&format!("result.{fmt}"), data, MAX)
        .map_err(|_| BAD_IMAGE)?;
    Ok(fmt)
}
const TOO_LARGE: &str = "IMAGE_RESPONSE_TOO_LARGE";
const INVALID_RESPONSE: &str = "IMAGE_RESPONSE_INVALID";
const BLOCKED: &str = "IMAGE_DOWNLOAD_BLOCKED";
const DOWNLOAD: &str = "IMAGE_DOWNLOAD_FAILED";
const BASE64: &str = "IMAGE_BASE64_INVALID";

async fn bounded(
    mut response: reqwest::Response,
    remaining: &mut usize,
    failure: &'static str,
) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|n| n > *remaining as u64)
    {
        return Err(TOO_LARGE);
    }
    let mut data = vec![];
    while let Some(chunk) = response.chunk().await.map_err(|_| failure)? {
        *remaining = remaining.checked_sub(chunk.len()).ok_or(TOO_LARGE)?;
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

/// A successful provider POST may point at an object store on a different domain.
/// Never let a result URL carry the model key or inherit credentials from the POST.
pub(super) fn destination(value: &str, base: &url::Url, key: Option<&[u8]>) -> Result<url::Url> {
    if value.len() > 32768 || value.contains('\\') || value.chars().any(char::is_control) {
        return Err(BLOCKED);
    }
    let url = url::Url::parse(value).map_err(|_| BLOCKED)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(BLOCKED);
    }
    if url.origin() != base.origin() {
        let host = url.domain().ok_or(BLOCKED)?;
        if url.scheme() != "https"
            || url.port().is_some()
            || !host.contains('.')
            || host.ends_with('.')
            || matches!(
                host.rsplit('.').next(),
                Some("localhost" | "local" | "internal" | "lan" | "home" | "localdomain" | "onion")
            )
            || !host.split('.').all(|s| {
                !s.is_empty()
                    && s.len() <= 63
                    && !s.starts_with('-')
                    && !s.ends_with('-')
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return Err(BLOCKED);
        }
        if let Some(secret) = key.filter(|k| !k.is_empty()) {
            let decoded = percent_encoding::percent_decode_str(value).collect::<Vec<_>>();
            if decoded.windows(secret.len()).any(|part| part == secret) {
                return Err(BLOCKED);
            }
        }
    }
    Ok(url)
}

// The test-only socket replaces a synthetic CDN after URL admission. Production
// has no endpoint override; it always connects to the checked public address set.
#[cfg(test)]
tokio::task_local! {pub(super) static TEST_CDN: std::net::SocketAddr;}

async fn download(url: url::Url, base: &url::Url, remaining: &mut usize) -> Result<Vec<u8>> {
    let builder = reqwest::Client::builder()
        .no_proxy()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60));
    let (builder, url) = if url.origin() != base.origin() {
        let host = url.domain().ok_or(BLOCKED)?;
        #[cfg(test)]
        if host == "cdn.example.invalid"
            && let Ok(addr) = TEST_CDN.try_with(|addr| *addr)
        {
            assert!(addr.ip().is_loopback());
            let local = url::Url::parse(&format!(
                "http://{addr}{}",
                &url[url::Position::BeforePath..]
            ))
            .unwrap();
            return fetch(builder, local, remaining).await;
        }
        let pinned = crate::public_https::resolve(builder, host, 443)
            .await
            .map_err(|issue| match issue {
                crate::public_https::Issue::Blocked => BLOCKED,
                crate::public_https::Issue::Unavailable => DOWNLOAD,
            })?;
        (pinned, url)
    } else {
        (builder, url)
    };
    fetch(builder, url, remaining).await
}

async fn fetch(
    builder: reqwest::ClientBuilder,
    url: url::Url,
    remaining: &mut usize,
) -> Result<Vec<u8>> {
    let response = builder
        .build()
        .map_err(|_| DOWNLOAD)?
        .get(url)
        .send()
        .await
        .map_err(|_| DOWNLOAD)?;
    if response.status().is_redirection() {
        return Err(BLOCKED);
    }
    if !response.status().is_success() {
        return Err(DOWNLOAD);
    }
    bounded(response, remaining, DOWNLOAD).await
}

async fn decode(
    item: &Value,
    base: &url::Url,
    key: Option<&[u8]>,
    remaining: &mut usize,
) -> Result<Vec<u8>> {
    let value = ["b64_json", "url"]
        .into_iter()
        .find_map(|field| {
            item[field]
                .as_str()
                .map(str::trim)
                .filter(|v| !v.is_empty())
        })
        .ok_or(INVALID_RESPONSE)?;
    if value
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        || value
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
    {
        let url = destination(value, base, key)?;
        return download(url, base, remaining).await;
    }
    let raw = if value
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
    {
        let (meta, raw) = value.split_once(',').ok_or(BASE64)?;
        let meta = meta.to_ascii_lowercase();
        if !meta.starts_with("data:image/") || !meta.ends_with(";base64") {
            return Err(BASE64);
        }
        raw
    } else {
        value
    };
    if raw.is_empty() {
        return Err(BASE64);
    }
    if raw.len() > remaining.div_ceil(3) * 4 {
        return Err(TOO_LARGE);
    }
    let data = STANDARD.decode(raw).map_err(|_| BASE64)?;
    *remaining = remaining.checked_sub(data.len()).ok_or(TOO_LARGE)?;
    Ok(data)
}
pub(super) async fn request(
    connection: Connection,
    body: Value,
    output: &Output,
    task: &mut Task,
) -> Result<()> {
    let method = if task.operation == "edit" {
        "edits"
    } else {
        "generations"
    };
    let url =
        url::Url::parse(&format!("{}/images/{method}", connection.base)).map_err(|_| INVALID)?;
    let target = Target {
        protocol: connection.protocol,
        key: connection.key,
        url: connection.base,
        model: connection.config.model_id,
        settings: Default::default(),
    };
    let response = target
        .post_to(url.clone(), &body)
        .map_err(|_| INVALID)?
        .timeout(Duration::from_secs(1200))
        .send()
        .await
        .map_err(|_| UNKNOWN)?;
    if !response.status().is_success() {
        return Err("IMAGE_HTTP_FAILED");
    }
    // The envelope and decoded file have separate budgets: the JSON may contain
    // Base64 expansion, or just a signed URL to a full-size result.
    let mut envelope = MAX.div_ceil(3) * 4 + 64 * 1024;
    let bytes = bounded(response, &mut envelope, UNKNOWN).await?;
    let response: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID_RESPONSE)?;
    drop(bytes);
    let items = response["data"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or(INVALID_RESPONSE)?;
    if items.len() > 16 {
        return Err(TOO_LARGE);
    }
    let mut remaining = MAX;
    let mut failure = None;
    for item in items {
        let result = async {
            let data = decode(
                item,
                &url,
                target.key.as_ref().map(|k| k.as_slice()),
                &mut remaining,
            )
            .await?;
            let fmt = verify(&data).map_err(|_| "IMAGE_RESULT_INVALID")?;
            if task
                .output_format
                .as_deref()
                .is_some_and(|requested| requested != fmt)
                || fmt == "gif" && task.output_format.as_deref() != Some("gif")
            {
                return Err("IMAGE_FORMAT_MISMATCH");
            }
            let id = Uuid::new_v4();
            output.publish(id, fmt, &data).map_err(|_| STORAGE)?;
            task.images.push(File {
                id,
                format: fmt.into(),
                relative_path: relative(id, fmt),
                bytes: data.len(),
                sha256: digest(&data),
            });
            Ok(())
        }
        .await;
        if let Err(e) = result {
            failure = Some(e);
        }
    }
    failure.map_or(Ok(()), Err)
}
