//! How long copies stay, what is never deleted, and what is taken out of them.
use super::copies::{failed, moment, names};
use super::*;
use archive::Record;

#[test]
fn old_copies_leave_and_other_files_stay() {
    let (tmp, store, owner, _) = setup();
    let (id, chat) = (owner.project_id, Uuid::new_v4());
    let base = tmp.path().join("first/site/.LLSOAI/zonecode");
    for day in [19, 20] {
        for record in [Record::Latest(json!({})), failed(None)] {
            store
                .archive_at(id, Some(chat), record, moment(day, 0))
                .unwrap();
        }
    }
    fs::write(base.join("chat/2026-12-19/.DS_Store"), "x").unwrap();
    let mine = base.join("error/2026-12-19").join(chat.to_string());
    fs::write(mine.join("mine.json"), "x").unwrap();
    fs::create_dir_all(base.join("chat/2026-01-01/photos")).unwrap();
    fs::create_dir_all(base.join("chat/keep")).unwrap();
    for n in 0..52 {
        store
            .archive_at(id, Some(chat), failed(Some(json!({}))), moment(26, n))
            .unwrap();
    }
    store
        .archive_at(id, Some(chat), Record::Latest(json!({})), moment(26, 60))
        .unwrap();
    let days = names(base.join("chat"));
    assert!(!days.contains(&"2026-12-19".to_owned()), "{days:?}");
    for day in ["2026-12-20", "2026-12-26", "keep"] {
        assert!(days.contains(&day.to_owned()), "{days:?}");
    }
    assert!(base.join("chat/2026-01-01/photos").is_dir());
    assert_eq!(names(mine), ["mine.json"]);
    let kept = names(base.join("error/2026-12-26").join(chat.to_string()));
    assert_eq!(kept.len(), 100);
    assert!(kept[0].starts_with("09-05-07-002-"), "{}", kept[0]);
}

/// Nothing is written through a link that somebody left in the project.
#[cfg(unix)]
#[test]
fn copies_do_not_follow_links() {
    let (tmp, store, owner, _) = setup();
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let root = tmp.path().join("first/site/.LLSOAI");
    let save = || store.archive(owner.project_id, None, Record::Latest(json!({})));
    std::os::unix::fs::symlink(&outside, &root).unwrap();
    assert!(save().is_err());
    fs::remove_file(&root).unwrap();
    fs::create_dir(&root).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("zonecode")).unwrap();
    assert!(save().is_err());
    assert!(names(outside).is_empty());
}

#[test]
fn credentials_are_taken_out() {
    let hidden = "[redacted]";
    let mut value = json!({
        "api_key": "short", "max_tokens": 4096, "headers": {"X-Api-Key": "abc", "Cookie": "a=b"},
        "messages": [{"content": "export OPENAI_API_KEY=abcdef123456 && run"}],
    });
    redact::json(&mut value);
    assert_eq!(value["api_key"], hidden);
    assert_eq!(value["max_tokens"], 4096);
    assert_eq!(value["headers"]["X-Api-Key"], hidden);
    assert_eq!(value["headers"]["Cookie"], hidden);
    let text = "export OPENAI_API_KEY=[redacted] && run";
    assert_eq!(value["messages"][0]["content"], text);
    let jwt = format!("eyJ{}.{}.sig", "a1".repeat(20), "b2".repeat(20));
    for (source, wanted) in [
        (
            "password: \"hunter2 x\", next",
            "password: \"[redacted]\", next",
        ),
        (
            "Authorization: Bearer abc123def456",
            "Authorization: Bearer [redacted]",
        ),
        (
            "Authorization=Token abcdefgh",
            "Authorization=Token [redacted]",
        ),
        (
            "curl -H 'Authorization: Basic YWxhZGRpbg==' x",
            "curl -H 'Authorization: Basic [redacted]' x",
        ),
        ("Authorization: abcdefgh", "Authorization: [redacted]"),
        ("mysql://root:pw@db/site", "mysql://[redacted]@db/site"),
        ("use sk-abcdefghijklmnop now", "use [redacted] now"),
        (&jwt, hidden),
        // Ordinary text and code stay as they are.
        ("token count, basic example", "token count, basic example"),
        (
            "password: string; https://a.b/c",
            "password: string; https://a.b/c",
        ),
        ("旅行计划 📄", "旅行计划 📄"),
    ] {
        assert_eq!(redact::text(source), wanted);
    }
    let pem = "a\n-----BEGIN PRIVATE KEY-----\nMII\n-----END PRIVATE KEY-----\nb";
    assert_eq!(redact::text(pem), "a\n[redacted]\nb");
    assert_eq!(redact::text(&"Ab1+".repeat(400)), "[binary omitted]");
}
