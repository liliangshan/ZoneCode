//! Limits carried by exactly one issued cookie. Never a browser jar or a domain-wide grant.
use crate::http_tool::scope::Scope;
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

pub(crate) fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Limits {
    pub(crate) name: String,
    pub(crate) prefix: String,
    pub(crate) secure: bool,
    pub(crate) expires: Option<i64>,
    pub(crate) session: Option<Uuid>,
    pub(crate) revoked: bool,
}

impl Limits {
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.name == other.name && self.prefix == other.prefix
    }

    pub(crate) fn active(&self, session: Uuid) -> bool {
        !self.revoked
            && self.expires.is_none_or(|end| end > now())
            && self.session.is_none_or(|s| s == session)
    }

    pub(crate) fn includes(&self, scope: &Scope) -> bool {
        Scope::prefix(&self.prefix).is_some_and(|base| base.includes(scope))
            && (!self.secure || scope.address().starts_with("https://"))
    }

    pub(crate) fn intersects(&self, scope: &Scope) -> bool {
        Scope::prefix(&self.prefix)
            .is_some_and(|base| base.includes(scope) || scope.includes(&base))
    }

    pub(crate) fn matches(&self, url: &Url, session: Uuid) -> bool {
        self.active(session)
            && (!self.secure || url.scheme() == "https")
            && Scope::prefix(&self.prefix)
                .and_then(|base| base.target(url.as_str()))
                .is_some()
    }

    /// Only exact-origin cookies are supported. Never silently broaden a Domain or Path.
    pub(crate) fn parse(raw: &str, target: &Url, received: i64) -> Option<(Self, String)> {
        let mut parts = raw.split(';');
        let pair = parts.next()?;
        let (name, value) = pair.split_once('=')?;
        if name.is_empty()
            || name.len() > 256
            || pair.len() > 4096
            || name.parse::<reqwest::header::HeaderName>().is_err()
            || !value
                .bytes()
                .all(|b| matches!(b,0x21|0x23..=0x2b|0x2d..=0x3a|0x3c..=0x5b|0x5d..=0x7e))
        {
            return None;
        }
        let cookie = ::cookie::Cookie::parse(raw).ok()?;
        if cookie.name_value() != (name, value) {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        let mut expires = None;
        let mut age = None;
        let mut path = None;
        for field in parts {
            let field = field.trim_start();
            let (attr, arg) = field
                .split_once('=')
                .map_or((field, None), |(a, v)| (a, Some(v)));
            let attr = attr.to_ascii_lowercase();
            if !seen.insert(attr.clone()) {
                return None;
            }
            match attr.as_str() {
                "secure" | "httponly" if arg.is_none() => {}
                "samesite"
                    if matches!(
                        arg?.to_ascii_lowercase().as_str(),
                        "strict" | "lax" | "none"
                    ) => {}
                "domain"
                    if arg?
                        .trim_start_matches('.')
                        .eq_ignore_ascii_case(target.host_str()?)
                        && !arg?.starts_with("..") => {}
                "path" if arg?.starts_with('/') => path = arg,
                "max-age" => {
                    let seconds = arg?;
                    if !seconds
                        .strip_prefix('-')
                        .unwrap_or(seconds)
                        .bytes()
                        .all(|b| b.is_ascii_digit())
                    {
                        return None;
                    }
                    age = Some(received.checked_add(seconds.parse::<i64>().ok()?)?);
                }
                "expires" => expires = Some(cookie.expires_datetime()?.unix_timestamp()),
                _ => return None,
            }
        }
        let secure = seen.contains("secure");
        if (secure && target.scheme() != "https")
            || (name.starts_with("__Secure-") && !secure)
            || (name.starts_with("__Host-")
                && (!secure || path != Some("/") || seen.contains("domain")))
        {
            return None;
        }
        let default = target
            .path()
            .rsplit_once('/')
            .map(|(dir, _)| dir)
            .filter(|s| !s.is_empty())
            .unwrap_or("/");
        let path = path.unwrap_or(default);
        let prefix = format!("{}{path}", target.origin().ascii_serialization());
        if Scope::prefix(&prefix)?.address() != prefix {
            return None;
        }
        let expires = age.or(expires);
        let revoked = value.is_empty() || expires.is_some_and(|end| end <= now());
        Some((
            Self {
                name: name.to_owned(),
                prefix,
                secure,
                expires,
                session: None,
                revoked,
            },
            pair.to_owned(),
        ))
    }
}
