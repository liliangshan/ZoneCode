//! Project pictures, videos and PDF files for the app's own page. The address names a project and a file in it.
use crate::storage::{
    Store,
    files::{Issue, media::Span},
};
use percent_encoding::percent_decode_str;
use tauri::http::{Request, Response};
use uuid::Uuid;

pub const SCHEME: &str = "zcfile";

/// One range only. Anything else is answered as if no range was given.
fn span(value: Option<&str>) -> Span {
    let parse = || {
        let (start, end) = value?.trim().strip_prefix("bytes=")?.split_once('-')?;
        Some(match (start.trim(), end.trim()) {
            ("", last) => Span::Last(last.parse().ok()?),
            (start, "") => Span::From(start.parse().ok()?, None),
            (start, end) => Span::From(start.parse().ok()?, Some(end.parse().ok()?)),
        })
    };
    parse().unwrap_or(Span::All)
}

/// The caller has checked that the request comes from the app's own page.
pub fn respond(store: &Store, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let range = request.headers().get("range").and_then(|v| v.to_str().ok());
    let wanted = span(range);
    let found = (|| {
        let uri = request.uri();
        if request.method() != "GET" || uri.host() != Some("localhost") {
            return Err(Issue::Unavailable);
        }
        let path = percent_decode_str(uri.path().trim_start_matches('/'))
            .decode_utf8()
            .map_err(|_| Issue::Unavailable)?;
        let (project, file) = path.split_once('/').ok_or(Issue::Unavailable)?;
        let project = Uuid::parse_str(project).map_err(|_| Issue::Unavailable)?;
        store.media(project, file, wanted)
    })();
    let response = Response::builder()
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .header("Referrer-Policy", "no-referrer")
        .header("Accept-Ranges", "bytes");
    match found {
        Ok(part) => {
            let length = part.bytes.len() as u64;
            let partial = wanted != Span::All;
            let mut response = response
                .status(if partial { 206 } else { 200 })
                .header("Content-Type", part.mime)
                .header("Content-Length", length);
            if partial {
                let end = part.start + length - 1;
                let range = format!("bytes {}-{end}/{}", part.start, part.size);
                response = response.header("Content-Range", range);
            }
            // A drawing may carry scripts. It is only used as a picture, and this also covers other uses.
            if part.mime.starts_with("image/") {
                response = response.header(
                    "Content-Security-Policy",
                    "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox",
                );
            }
            response.body(part.bytes)
        }
        Err(issue) => response
            .status(if issue == Issue::Limit { 416 } else { 404 })
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(Vec::new()),
    }
    .expect("constant response headers")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    /// A file far above the text limit is read in parts, by its project-relative path only.
    #[test]
    fn large_files_come_in_parts() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("data")).unwrap();
        let dir = root.path().join("site");
        fs::create_dir_all(dir.join(".LLSOAI/zonecode")).unwrap();
        let id = store.register(&dir).unwrap().project_id;
        let size = 5u64 << 30;
        let mut film = fs::File::create(dir.join("影片 #1 100%.mp4")).unwrap();
        film.write_all(b"head").unwrap();
        film.set_len(size).unwrap();
        fs::write(dir.join("big.pdf"), vec![7; 9 << 20]).unwrap();
        fs::write(dir.join("empty.png"), "").unwrap();
        for name in ["page.html", "notes.txt", ".env.png", ".LLSOAI/a.png"] {
            fs::write(dir.join(name), "x").unwrap();
        }
        fs::write(dir.join(".LLSOAI/zonecode/a.png"), "x").unwrap();
        let get = |path: &str, range: Option<&str>| {
            let path: String = path.bytes().map(|b| format!("%{b:02X}")).collect();
            let mut request =
                Request::builder().uri(format!("zcfile://localhost/{id}%2F{path}?v=1"));
            if let Some(range) = range {
                request = request.header("Range", range);
            }
            respond(&store, &request.body(vec![]).unwrap())
        };
        let film = "影片 #1 100%.mp4";
        for (range, start, length) in [
            (Some("bytes=0-1"), 0, 2),
            (Some("bytes=0-"), 0, 4 << 20),
            (Some("bytes=5368709000-"), 5368709000, 120),
            (Some("bytes=-10"), size - 10, 10),
        ] {
            let reply = get(film, range);
            assert_eq!((reply.status().as_u16(), reply.body().len()), (206, length));
            let end = start + length as u64 - 1;
            assert_eq!(
                reply.headers()["Content-Range"],
                format!("bytes {start}-{end}/{size}")
            );
            assert_eq!(reply.headers()["Content-Type"], "video/mp4");
        }
        assert_eq!(get(film, Some("bytes=0-3")).body(), b"head");
        for range in ["bytes=5368709120-", "bytes=9-3", "bytes=-0"] {
            assert_eq!(get(film, Some(range)).status(), 416);
        }
        fs::copy(dir.join("big.pdf"), dir.join("big.webm")).unwrap();
        assert_eq!(get("big.webm", None).body().len(), 9 << 20);
        let whole = get("big.pdf", None);
        assert_eq!(
            (whole.status().as_u16(), whole.body().len()),
            (200, 9 << 20)
        );
        assert_eq!(get("empty.png", None).status(), 200);
        assert_eq!(get(".LLSOAI/a.png", None).status(), 200);
        for path in [
            "page.html",
            "notes.txt",
            ".env.png",
            "missing.png",
            "../site/big.pdf",
            "/etc/a.png",
            ".LLSOAI/zonecode/a.png",
            "",
        ] {
            let reply = get(path, None);
            assert!(reply.status() == 404 && reply.body().is_empty(), "{path}");
        }
        let version = store.media_version(id, "big.pdf").unwrap();
        assert_eq!(store.media_version(id, "big.pdf").unwrap(), version);
        fs::write(dir.join("big.pdf"), "changed").unwrap();
        assert_ne!(store.media_version(id, "big.pdf").unwrap(), version);
        assert!(store.media_version(id, "page.html").is_err());
        assert!(store.file_changes(id).unwrap().is_empty());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.path().join("site/big.pdf"), dir.join("link.pdf"))
                .unwrap();
            assert_eq!(get("link.pdf", None).status(), 404);
        }
    }
}
