//! Directory identity v1. The controller recomputes this for every grant; here it only describes a verified
//! local root and recognizes a conflicting catalog row. The original URI always stays the routing path, and a
//! path received from the service is compared as text, never opened.
use crate::storage::digest;
use icu_normalizer::ComposingNormalizerBorrowed;
use percent_encoding::percent_decode_str;
use serde::Serialize;
use std::{fs, io, path::Path};

/// How a volume treats two names. Unknown is an answer: the user is asked instead of the controller guessing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Comparison {
    Sensitive,
    Insensitive,
    Unknown,
}

/// The complete evidence sent for one explicitly selected project. It contains no derived key: the controller
/// must not accept one from a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RootDescription {
    pub workspace_path: String,
    pub platform: &'static str,
    pub case: Comparison,
    pub unicode: Comparison,
}

/// Structural identity: scheme, full authority, root and ordered segments, plus the versioned digest of them.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct DirectoryIdentity {
    pub parts: Vec<String>,
    pub exact: String,
}

/// Hash the rule version and every field behind its big-endian byte length.
fn directory_digest(parts: &[String]) -> String {
    let mut bytes = Vec::new();
    for field in std::iter::once("1").chain(parts.iter().map(String::as_str)) {
        bytes.extend((field.len() as u32).to_be_bytes());
        bytes.extend(field.as_bytes());
    }
    digest(&bytes)
}

/// Decode one name exactly once. A malformed escape is refused, unlike the lenient library default.
fn decode(raw: &str) -> Option<String> {
    let mut rest = raw;
    while let Some(at) = rest.find('%') {
        let escape = rest.as_bytes().get(at + 1..at + 3)?;
        if !escape.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        rest = &rest[at + 3..];
    }
    let name = percent_decode_str(raw).decode_utf8().ok()?.into_owned();
    (!name.contains(['/', '\\']) && !name.chars().any(char::is_control)).then_some(name)
}

fn drive(name: &str) -> bool {
    matches!(name.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic())
}

/// Derive the identity from the untouched text. None means the controller would refuse or review this URI.
pub(super) fn directory_identity_v1(uri: &str, windows: bool) -> Option<DirectoryIdentity> {
    if uri.len() > 8192 || uri.contains(['?', '#', '\\']) || uri.chars().any(char::is_control) {
        return None;
    }
    let (scheme, rest) = uri.split_once("://")?;
    let (host, path) = rest.split_once('/')?;
    let authority = decode(host)?;
    let remote = match scheme {
        "file" => false,
        "vscode-remote" => true,
        _ => return None,
    };
    if authority.contains(['@', ' ']) || authority.is_empty() == remote {
        return None;
    }
    let mut names = Vec::new();
    if !path.is_empty() {
        // Split on literal separators first; %2F inside a name is an error, not another level.
        for raw in path.strip_suffix('/').unwrap_or(path).split('/') {
            let name = decode(raw)?;
            if matches!(name.as_str(), "" | "." | "..") {
                return None;
            }
            names.push(name);
        }
    }
    let mut root = "/".to_owned();
    if windows {
        if !names.first().is_some_and(|name| drive(name)) {
            return None;
        }
        root = names.remove(0).to_ascii_uppercase();
    }
    let mut parts = vec![scheme.to_owned(), authority, root];
    parts.append(&mut names);
    let exact = directory_digest(&parts);
    Some(DirectoryIdentity { parts, exact })
}

/// Fold names that some volume could treat as equal. This is wider than any one volume and only finds conflicts.
fn fold(name: &str) -> String {
    let nfc = ComposingNormalizerBorrowed::new_nfc();
    // Upper-casing between two lower-casings joins ß/ss and both sigmas without a second Unicode table.
    let folded: String = nfc
        .normalize(name)
        .chars()
        .flat_map(char::to_lowercase)
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect();
    nfc.normalize(&folded).into_owned()
}

/// Compare-ready names of any saved row. Old rows may use text that v1 refuses, such as a repeated separator; they
/// are split loosely so that they stay visible as a conflict.
fn comparable(uri: &str) -> Option<Vec<String>> {
    let (scheme, rest) = uri.split_once("://")?;
    let (host, path) = rest.split_once('/')?;
    let first = path.split('/').next().and_then(decode);
    let parts = match directory_identity_v1(uri, first.is_some_and(|name| drive(&name))) {
        Some(identity) => identity.parts,
        None => {
            let path = percent_decode_str(path).decode_utf8_lossy();
            [scheme, host, "/"]
                .into_iter()
                .chain(path.split(['/', '\\']).filter(|name| !name.is_empty()))
                .map(str::to_owned)
                .collect()
        }
    };
    let mut parts: Vec<_> = parts.iter().map(|name| fold(name)).collect();
    // A drive below a POSIX root and a Windows drive root cannot be told apart in an old row.
    if parts.len() > 3 && parts[2] == "/" && drive(&parts[3]) {
        parts.remove(2);
    }
    Some(parts)
}

/// Whether two URIs could name one directory. True never means that the other row is ours.
pub(super) fn may_match(left: &str, right: &str) -> bool {
    left == right || matches!((comparable(left), comparable(right)), (Some(a), Some(b)) if a == b)
}

#[cfg(unix)]
fn same_entry(left: &Path, right: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let (left, right) = (fs::symlink_metadata(left)?, fs::symlink_metadata(right)?);
    Ok(left.dev() == right.dev() && left.ino() == right.ino())
}

#[cfg(windows)]
fn same_entry(left: &Path, right: &Path) -> io::Result<bool> {
    same_file::is_same_file(left, right)
}

/// Look up one name of the real root under another spelling. Nothing is created and no directory is listed.
fn probe(parent: &Path, name: &str, other: &str) -> Comparison {
    let own = parent.join(name);
    if fs::symlink_metadata(&own).is_err() {
        return Comparison::Unknown; // The root itself is gone; a second missing name proves nothing.
    }
    match same_entry(&own, &parent.join(other)) {
        Ok(true) => Comparison::Insensitive,
        Ok(false) => Comparison::Sensitive,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Comparison::Sensitive,
        Err(_) => Comparison::Unknown,
    }
}

/// Merge the levels of one root. Mixed volumes, or a level that cannot be tested, leave the whole answer unknown.
fn combine(levels: impl IntoIterator<Item = Comparison>) -> Comparison {
    levels
        .into_iter()
        .reduce(|all, next| {
            if all == next {
                all
            } else {
                Comparison::Unknown
            }
        })
        .unwrap_or(Comparison::Unknown)
}

/// Describe a root already verified by `Store::office_directory`. Platform and comparison come from this computer,
/// never from the operating system name alone.
pub(crate) fn describe_root(path: &Path, uri: String) -> RootDescription {
    let nfc = ComposingNormalizerBorrowed::new_nfc();
    let (mut case, mut unicode) = (Vec::new(), Vec::new());
    for level in path.ancestors() {
        let (Some(parent), Some(name)) = (level.parent(), level.file_name()) else {
            continue;
        };
        let Some(name) = name.to_str() else {
            case.push(Comparison::Unknown);
            unicode.push(Comparison::Unknown);
            continue;
        };
        let swapped: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect();
        if swapped != name {
            case.push(probe(parent, name, &swapped));
        } else if name.chars().any(|c| c.is_lowercase() || c.is_uppercase()) {
            case.push(Comparison::Unknown); // Only non-ASCII letters: volumes fold those differently.
        }
        let composed = nfc.normalize(name);
        let decomposed = icu_normalizer::DecomposingNormalizerBorrowed::new_nfd().normalize(name);
        if composed != decomposed {
            let other = if composed == name {
                &decomposed
            } else {
                &composed
            };
            unicode.push(probe(parent, name, other));
        }
    }
    RootDescription {
        workspace_path: uri,
        platform: if cfg!(windows) { "windows" } else { "posix" },
        case: combine(case),
        unicode: combine(unicode),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Fixture {
        version: u8,
        roots: Vec<Root>,
        relations: Vec<Relation>,
    }
    #[derive(Deserialize)]
    struct Root {
        id: String,
        platform: String,
        uri: String,
        #[serde(default)]
        parts: Vec<String>,
        #[serde(default)]
        key: String,
        #[serde(default)]
        expect: String,
    }
    #[derive(Deserialize)]
    struct Relation {
        left: String,
        right: String,
        expect: String,
    }

    /// The digests come from a separate implementation of the written rules, not from the controller's code.
    #[test]
    fn shared_directory_contract() {
        let fixture: Fixture = serde_json::from_str(include_str!(
            "../../../tests/remote-owner/directory-key-v1.json"
        ))
        .unwrap();
        assert_eq!((fixture.version, fixture.roots.len()), (1, 46));
        let uri = |id: &str| {
            fixture
                .roots
                .iter()
                .find(|row| row.id == id)
                .unwrap()
                .uri
                .as_str()
        };
        for row in &fixture.roots {
            let found = directory_identity_v1(&row.uri, row.platform == "windows");
            if row.expect.is_empty() {
                let found = found.unwrap_or_else(|| panic!("{} was refused", row.id));
                assert_eq!(
                    (&found.parts, &found.exact),
                    (&row.parts, &row.key),
                    "{}",
                    row.id
                );
            } else {
                assert!(found.is_none(), "{} was accepted", row.id);
            }
        }
        // Without evidence from the other host, everything except proven different text is a conflict.
        for row in &fixture.relations {
            let distinct = row.expect == "different"
                && !matches!(row.left.as_str(), "upper" | "nfc" | "accentUpper");
            assert_eq!(
                may_match(uri(&row.left), uri(&row.right)),
                !distinct,
                "{}/{}",
                row.left,
                row.right
            );
        }
    }

    #[test]
    fn loose_rows_stay_conflicts() {
        for (row, own) in [
            ("file:///demo//site", "file:///demo/site"),
            ("file:///demo/a%2Fb", "file:///demo/a/b"),
            ("file:///Demo/STRASSE/", "file:///demo/stra%C3%9Fe"),
            (
                "file:///demo/%CE%9F%CE%94%CE%9F%CE%A3",
                "file:///demo/%CE%BF%CE%B4%CE%BF%CF%82",
            ),
            ("file:///c%3A/site", "file:///C:/site/"),
        ] {
            assert!(may_match(row, own), "{row}");
        }
        for (row, own) in [
            ("vscode-remote://host-a/site", "file:///site"),
            ("file:///demo/+", "file:///demo/%20"),
            ("file:///demo/site-2", "file:///demo/site"),
            ("not a uri", "file:///demo/site"),
        ] {
            assert!(!may_match(row, own), "{row}");
        }
    }

    /// Compare the report with this machine's own lookups instead of assuming a default for the platform.
    #[test]
    fn describes_the_actual_volume() {
        let parent = tempfile::tempdir().unwrap();
        let parent = parent.path().canonicalize().unwrap();
        let root = parent.join("Site-é");
        fs::create_dir(&root).unwrap();
        let expected = |other: &str| {
            if parent.join(other).exists() {
                Comparison::Insensitive
            } else {
                Comparison::Sensitive
            }
        };
        let uri = "file:///untouched/%2520/+".to_owned();
        let found = describe_root(&root, uri.clone());
        assert_eq!(found.workspace_path, uri);
        assert_eq!(
            found.platform,
            if cfg!(windows) { "windows" } else { "posix" }
        );
        assert!([expected("sITE-é"), Comparison::Unknown].contains(&found.case));
        assert_eq!(found.unicode, expected("Site-e\u{301}"));
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
        let gone = describe_root(&parent.join("gone-é"), uri);
        assert_eq!(
            (gone.case, gone.unicode),
            (Comparison::Unknown, Comparison::Unknown)
        );
        assert_eq!(
            serde_json::to_value(&found)
                .unwrap()
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            ["case", "platform", "unicode", "workspacePath"]
        );
    }

    #[test]
    fn mixed_volumes_are_unknown() {
        use Comparison::{Insensitive, Sensitive, Unknown};
        assert_eq!(combine([]), Unknown);
        assert_eq!(combine([Sensitive, Sensitive]), Sensitive);
        assert_eq!(combine([Insensitive, Insensitive]), Insensitive);
        assert_eq!(combine([Insensitive, Sensitive]), Unknown);
        assert_eq!(combine([Unknown, Sensitive]), Unknown);
    }
}
