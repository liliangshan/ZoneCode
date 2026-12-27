//! Credentials authorize one origin and a directory boundary, not a domain suffix.
use icu_normalizer::ComposingNormalizerBorrowed;
use percent_encoding::percent_decode_str;
use url::{Host, Url};

const MAX_URL: usize = 32 * 1024;

/// Invariant: the prefix has no query, fragment, user info or ambiguous path.
pub(crate) struct Scope(Url);

impl Scope {
    pub(crate) fn prefix(raw: &str) -> Option<Self> {
        if raw.contains(['?', '#']) {
            return None;
        }
        parse(raw).map(Self)
    }

    pub(crate) fn address(&self) -> &str {
        self.0.as_str()
    }

    /// Only a display/filter key. Ports and subdomains still matter to authorization.
    pub(crate) fn domain(&self) -> &str {
        self.0.host_str().expect("validated HTTP host")
    }

    pub(crate) fn includes(&self, narrower: &Self) -> bool {
        self.contains(&narrower.0)
    }

    /// Return the very URL to send. Do not join, decode or parse it a second time.
    pub(crate) fn target(&self, raw: &str) -> Option<Url> {
        parse(raw).filter(|url| self.contains(url))
    }

    fn contains(&self, url: &Url) -> bool {
        let base = self.0.path();
        url.origin() == self.0.origin()
            && url
                .path()
                .strip_prefix(base)
                .is_some_and(|rest| rest.is_empty() || base.ends_with('/') || rest.starts_with('/'))
    }
}

/// URL parsing removes dot segments and tolerates missing slashes and empty user info.
/// Check the original authority and path first, before that evidence disappears.
fn parse(raw: &str) -> Option<Url> {
    if raw.len() > MAX_URL
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let (scheme, tail) = raw.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let head = tail.split(['?', '#']).next()?;
    let (authority, path) = head.split_once('/').unwrap_or((head, ""));
    if authority.is_empty()
        || authority.contains(['@', '%'])
        || authority.ends_with(':')
        || !safe_path(path)
    {
        return None;
    }
    let mut url = Url::parse(raw).ok()?;
    super::check(&url).ok()?;
    if url.port() == Some(0) {
        return None;
    }
    match url.host()? {
        Host::Ipv4(ip) => {
            // No abbreviated, octal or integer aliases for the displayed IP.
            if authority.split(':').next()? != ip.to_string() {
                return None;
            }
        }
        Host::Domain(name) => {
            if name.len() > 253
                || name.split('.').any(|label| {
                    label.is_empty()
                        || label.len() > 63
                        || label.starts_with('-')
                        || label.ends_with('-')
                        || !label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                return None;
            }
        }
        Host::Ipv6(_) => {}
    }
    url.set_fragment(None);
    // A stored prefix must fit again when loaded after percent encoding and IDNA conversion.
    (url.as_str().len() <= MAX_URL).then_some(url)
}

fn safe_path(path: &str) -> bool {
    if path.starts_with('/') || path.contains("//") {
        return false;
    }
    let normalizer = ComposingNormalizerBorrowed::new_nfkc();
    path.split('/').all(|segment| {
        let Ok(decoded) = percent_decode_str(segment).decode_utf8() else {
            return false;
        };
        // A remaining percent is either a malformed escape or another decoding pass.
        // Reject matrix parameters and names that trim to dot segments on other stacks.
        !decoded.contains(['%', '/', '\\', '?', '#', ';'])
            && !decoded.ends_with(['.', ' '])
            && !decoded.chars().any(char::is_control)
            && normalizer.normalize(&decoded) == decoded
    })
}
