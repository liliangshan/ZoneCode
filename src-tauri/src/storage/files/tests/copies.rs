//! Copies of requests: what is written, what is taken out, how long it stays and who may open it.
use super::*;
use archive::Record;
use time::{Date, Month, PrimitiveDateTime};

pub(super) fn names(dir: PathBuf) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

pub(super) fn moment(day: u8, milli: u16) -> PrimitiveDateTime {
    let date = Date::from_calendar_date(2026, Month::December, day).unwrap();
    PrimitiveDateTime::new(date, time::Time::from_hms_milli(9, 5, 7, milli).unwrap())
}

pub(super) fn failed(request: Option<Value>) -> Record {
    Record::Failed {
        label: "503".into(),
        detail: json!({"response": "busy"}),
        request,
    }
}

fn read(path: PathBuf) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn responses_copies_start_with_the_model_after_redaction() {
    let (tmp, store, owner, _) = setup();
    let base = tmp.path().join("first/site/.LLSOAI/zonecode");
    let request = json!({"input":[{"role":"user","content":"fixture"}],"model":"local/one","api_key":"omit-this-value"});
    for record in [
        Record::Latest(request.clone()),
        Record::Compact(request.clone()),
        failed(Some(request.clone())),
    ] {
        store
            .archive_at(owner.project_id, None, record, moment(26, 1))
            .unwrap();
    }
    let mut checked = 0;
    for kind in ["chat", "error"] {
        let dir = base.join(kind).join("2026-12-26/no-session");
        for file in names(dir.clone()) {
            if kind == "error" && !file.ends_with(".request.json") {
                continue;
            }
            let copy = fs::read_to_string(dir.join(file)).unwrap();
            assert!(copy.starts_with("{\n  \"model\": \"local/one\","));
            assert!(!copy.contains("omit-this-value"));
            let parsed: Value = serde_json::from_str(&copy).unwrap();
            assert_eq!(parsed["input"], request["input"]);
            checked += 1;
        }
    }
    assert_eq!(checked, 3);
}

#[test]
fn copies_are_sorted_by_day_and_chat() {
    let (tmp, store, owner, _) = setup();
    let (id, chat) = (owner.project_id, Uuid::new_v4());
    let base = tmp.path().join("first/site/.LLSOAI/zonecode");
    let save = |session, record, milli| {
        store
            .archive_at(id, session, record, moment(26, milli))
            .unwrap();
    };
    save(Some(chat), Record::Latest(json!({"n": 1})), 1);
    save(Some(chat), Record::Latest(json!({"n": 2})), 2);
    save(Some(chat), Record::Compact(json!({"n": 3})), 3);
    save(None, failed(None), 4);
    save(Some(chat), failed(Some(json!({"n": 5}))), 5);
    assert_eq!(fs::read(base.join(".gitignore")).unwrap(), b"*\n");
    let day = base.join("chat/2026-12-26").join(chat.to_string());
    assert_eq!(
        names(day.clone()),
        ["compact-09-05-07-003.json", "latest.json"]
    );
    assert_eq!(read(day.join("latest.json")), json!({"n": 2}));

    let day = base.join("error/2026-12-26");
    let alone = names(day.join("no-session"));
    assert!(alone.len() == 1 && alone[0].starts_with("09-05-07-004-503-"));
    assert!(read(day.join("no-session").join(&alone[0]))["request"].is_null());
    let day = day.join(chat.to_string());
    let both = names(day.clone());
    assert_eq!(both.len(), 2);
    let detail = read(day.join(&both[0]));
    assert_eq!(detail["time"], "2026-12-26 09:05:07.005");
    assert_eq!(detail["request"], json!(both[1]));
    assert_eq!(read(day.join(&both[1])), json!({"n": 5}));

    // The tree shows them, the file manager may show where they are, and read_file opens the redacted JSON read-only.
    let folder = format!(".LLSOAI/zonecode/chat/2026-12-26/{chat}");
    let file = format!("{folder}/latest.json");
    assert_eq!(store.list_files(id, &folder).unwrap().len(), 2);
    for path in [&file, &file.replace("zonecode", "ZoneCode")] {
        let text = store.read_file(id, path).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"n": 2})
        );
    }
    let root = tmp.path().canonicalize().unwrap().join("first/site");
    assert_eq!(store.locate(id, &file).unwrap(), root.join(&file));
    assert_eq!(store.locate(id, &folder).unwrap(), root.join(&folder));
    for path in [
        "",
        "missing",
        "../site",
        "/etc/hosts",
        ".LLSOAI/zonecode-mcp",
    ] {
        assert!(store.locate(id, path).is_err(), "{path}");
    }
    assert!(store.file_changes(id).unwrap().is_empty());
}
