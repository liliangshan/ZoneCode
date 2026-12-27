//! A project-scoped request is prepared once, then handed to the transport only after admission.
mod candidates;
mod response;
use super::{BODY_LIMIT, HEADER_LIMIT, METHODS, Request, Result, check, header_name};
use crate::storage::credentials::{Fields, Inject, Input, Selection, unique_object};
use reqwest::{Client, Method, header::HeaderValue};
use serde_json::{Value, value::RawValue};
use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
};
use url::{Host, Url};

const NETWORK: &str = "HTTP_NETWORK_ERROR";
const INVALID: &str = "HTTP_INVALID_ARGUMENTS";
const BLOCKED: &str = "HTTP_ADDRESS_NOT_ALLOWED";

/// Validate the original options with the same limits as a plain request. Only remove the ID.
fn business(args: &Value) -> Result<Request> {
    let mut args = args.clone();
    let id = args
        .as_object_mut()
        .and_then(|obj| obj.remove("credential"))
        .ok_or(INVALID)?;
    if !id.as_str().is_some_and(|id| {
        (1..=64).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    }) {
        return Err(INVALID);
    }
    let request = super::parse(&args)?;
    if let Some(headers) = args["options"]["headers"].as_object()
        && headers
            .keys()
            .filter(|key| key.eq_ignore_ascii_case("content-type"))
            .count()
            > 1
    {
        return Err("HTTP_INVALID_HEADERS");
    }
    Ok(request)
}

pub(crate) fn method(args: &Value) -> Option<Method> {
    Some(business(args).ok()?.method)
}

/// Keep exact leaf representations, including integers outside the range of f64. Validate before
/// collecting the map: serde_json maps alone would silently accept duplicate nested keys.
fn merged(raw: &str, business: Option<&str>) -> Result<String> {
    const CONFLICT: &str = "HTTP_BODY_CONFLICT";
    let Some(body) = business.filter(|s| !s.is_empty()) else {
        return Ok(raw.to_owned());
    };
    unique_object(body).map_err(|_| CONFLICT)?;
    type Object<'a> = BTreeMap<String, &'a RawValue>;
    let mut map: Object<'_> = serde_json::from_str(body).map_err(|_| CONFLICT)?;
    let values: Object<'_> = serde_json::from_str(raw).map_err(|_| CONFLICT)?;
    map.extend(values);
    serde_json::to_string(&map).map_err(|_| CONFLICT)
}

pub(crate) struct Prepared {
    request: Request,
    echoes: response::Echoes,
    scope: super::scope::Scope,
}

pub(crate) fn prepare(
    selected: &Selection,
    fields: &Fields,
    value: &Input,
    args: &Value,
) -> Result<Prepared> {
    let mut request = business(args)?;
    request.url.set_fragment(None);
    if request.url != *selected.target()
        || !fields
            .id
            .eq_ignore_ascii_case(args["credential"].as_str().ok_or(INVALID)?)
    {
        return Err(INVALID);
    }
    request.url = selected.target().clone();
    check(&request.url)?;
    let key = fields.key.as_deref().map(header_name).transpose()?;
    if let Some(key) = &key {
        request.headers.remove(key);
    }
    for name in request.headers.keys() {
        if crate::storage::files::redact::sensitive(name.as_str()) || name == "cookie2" {
            return Err("HTTP_INVALID_HEADERS");
        }
    }
    let mut echoes = match (fields.inject, value, key) {
        (Inject::Header, Input::Text(raw), Some(key)) => {
            let mut v = HeaderValue::from_str(raw).map_err(|_| "HTTP_INVALID_HEADERS")?;
            v.set_sensitive(true);
            request.headers.insert(key, v);
            response::Echoes::new(raw, false)
        }
        (Inject::Body, Input::Text(raw), None) => {
            if request.body.is_some() {
                return Err("HTTP_BODY_CONFLICT");
            }
            request.body = Some(raw.to_string());
            response::Echoes::new(raw, false)
        }
        (Inject::Body, Input::Json(raw), None) => {
            let kind = request
                .headers
                .entry("content-type")
                .or_insert(HeaderValue::from_static("application/json"));
            if !kind
                .to_str()
                .ok()
                .and_then(|s| s.parse::<mime::Mime>().ok())
                .is_some_and(|m| {
                    m.type_() == mime::APPLICATION
                        && (m.subtype() == mime::JSON || m.suffix() == Some(mime::JSON))
                        && m.params()
                            .all(|(k, v)| k != mime::CHARSET || v == mime::UTF_8)
                })
                || request.headers.contains_key("content-encoding")
            {
                return Err("HTTP_CONTENT_TYPE_CONFLICT");
            }
            request.body = Some(merged(raw, request.body.as_deref())?);
            response::Echoes::new(raw, true)
        }
        _ => return Err(INVALID),
    };
    if !METHODS.contains(&request.method.as_str()) {
        return Err("HTTP_INVALID_METHOD");
    }
    if request.body.is_some() && matches!(request.method, Method::GET | Method::HEAD) {
        return Err("HTTP_BODY_NOT_ALLOWED");
    }
    if request
        .body
        .as_ref()
        .is_some_and(|body| body.len() > BODY_LIMIT)
    {
        return Err("HTTP_BODY_TOO_LARGE");
    }
    let mut bytes = 0;
    for (name, value) in &request.headers {
        header_name(name.as_str())?;
        if name.as_str().starts_with("proxy-")
            || matches!(name.as_str(), "keep-alive" | "expect" | "http2-settings")
        {
            return Err("HTTP_TRANSPORT_HEADER_NOT_ALLOWED");
        }
        bytes += name.as_str().len() + value.as_bytes().len();
    }
    if bytes > HEADER_LIMIT {
        return Err("HTTP_HEADERS_TOO_LARGE");
    }
    echoes.business_input(args, &request.url);
    let scope = super::scope::Scope::prefix(&fields.url_prefix).ok_or(INVALID)?;
    Ok(Prepared {
        request,
        echoes,
        scope,
    })
}

// A private address is authorized only when named literally in the saved prefix. A hostname
// is not approval for a future LAN destination. Treat mapped v4 the same as native v4.
fn public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            !v.is_private()
                && !v.is_loopback()
                && !v.is_link_local()
                && !v.is_documentation()
                && !matches!(
                    v.octets(),
                    [0 | 224..=255, ..]
                        | [100, 64..=127, ..]
                        | [192, 0, 0, _]
                        | [192, 88, 99, _]
                        | [198, 18..=19, ..]
                )
        }
        IpAddr::V6(v) => {
            matches!(v.segments(), [0x2000..=0x3fff, ..])
                && !matches!(
                    v.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, ..]
                )
        }
    }
}

fn checked_client(url: &Url, addresses: &[SocketAddr]) -> Result<Client> {
    check(url)?;
    let mut client = super::client_builder().http1_only();
    if let Some(Host::Domain(name)) = url.host() {
        if addresses.is_empty() {
            return Err(NETWORK);
        }
        for addr in addresses {
            let ip = addr.ip().to_canonical();
            if super::metadata(ip) {
                return Err("HTTP_METADATA_ADDRESS_BLOCKED");
            }
            if addr.port() != url.port_or_known_default().ok_or(BLOCKED)?
                || !(if name == "localhost" {
                    ip.is_loopback()
                } else {
                    public(ip)
                })
            {
                return Err(BLOCKED);
            }
        }
        client = client.resolve_to_addrs(name, addresses);
    }
    client.build().map_err(|_| NETWORK)
}

pub(crate) struct Outcome {
    pub result: Value,
    pub withheld: bool,
    pub batch: crate::storage::credentials::reference::Batch,
}

/// Resolve before the final admission. Construct the future without polling it: no socket is
/// opened until the owner takes the writer and durably registers this exact attempt.
impl Prepared {
    pub(crate) async fn connect(
        self,
        deadline: tokio::time::Instant,
    ) -> Result<impl Future<Output = Result<Outcome>>> {
        let target = &self.request.url;
        let addresses = if let Some(Host::Domain(name)) = target.host() {
            let port = target.port_or_known_default().ok_or(NETWORK)?;
            tokio::net::lookup_host((name, port))
                .await
                .map_err(|_| NETWORK)?
                .collect()
        } else {
            Vec::new()
        };
        let client = checked_client(target, &addresses)?;
        let mut call = client
            .request(self.request.method, target.clone())
            .headers(self.request.headers);
        if let Some(body) = self.request.body {
            call = call.body(body);
        }
        let request = call.build().map_err(|_| INVALID)?;
        Ok(async move {
            let response = client.execute(request).await.map_err(|_| NETWORK)?;
            Ok(response::clean(response, self.echoes, &self.scope, deadline).await)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p21_dns_is_all_or_nothing_before_any_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let target = Url::parse(&format!("http://public.invalid:{port}/api/")).unwrap();
        let localhost = Url::parse(&format!("http://localhost:{port}/api/")).unwrap();
        let addr = |s: &str| SocketAddr::new(s.parse().unwrap(), port);
        let public = addr("8.8.8.8");
        assert!(checked_client(&target, &[public, addr("2606:4700:4700::1111")]).is_ok());
        assert!(checked_client(&target, &[]).is_err());
        for ip in [
            "127.0.0.1",
            "::1",
            "169.254.169.254",
            "100.100.100.200",
            "fd00:ec2::254",
            "192.168.1.1",
            "10.2.0.1",
            "172.18.1.1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "fd00::4",
            "fe80::1",
            "100.64.0.1",
            "0.0.0.0",
            "64:ff9b::a00:1",
        ] {
            assert!(
                checked_client(&target, &[public, addr(ip)]).is_err(),
                "{ip}"
            );
            assert!(
                checked_client(&target, &[addr(ip), public]).is_err(),
                "{ip}"
            );
        }
        assert!(checked_client(&localhost, &[addr("::1"), listener.local_addr().unwrap()]).is_ok());
        assert!(checked_client(&localhost, &[addr("127.0.0.1"), public]).is_err());
        assert!(listener.accept().is_err());
    }
}
