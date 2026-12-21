//! The source and the existing catalog are both synthetic; failures never print their contents.
use super::*;
use std::cell::Cell;

// Keep the trailing space: shrinking or growing this input by a space still yields valid JSON.
const VALID: &str = r#"{"version":1,"providers":[{"id":"a","name":"First","apiType":"openai-compatible","baseUrl":"http://127.0.0.1/v1","models":[{"modelId":"m"}]}]} "#;

fn fixture() -> (tempfile::TempDir, Store, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    store
        .add_provider(ProviderInput {
            id: Uuid::new_v4(),
            name: "Existing".into(),
            protocol: Protocol::Anthropic,
            models: vec!["local".into()],
        })
        .unwrap();
    let path = tmp.path().join("source.json");
    fs::write(&path, VALID).unwrap();
    (tmp, store, path)
}

fn pair(store: &Store) -> [Vec<u8>; 2] {
    ["providers.json", "models.json"]
        .map(|name| fs::read(store.root.join("models").join(name)).unwrap())
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Step {
    BeforeOpen,
    #[cfg(unix)]
    DuringRead,
    #[cfg(unix)]
    AfterRead,
}

type Intervention = (Step, fn(&Path));
thread_local! {
    static CHANGE: Cell<Option<Intervention>> = const { Cell::new(None) };
}

pub(super) fn hit(path: &Path, current: Step) {
    if let Some((when, change)) = CHANGE.get()
        && current == when
    {
        CHANGE.set(None);
        change(path);
    }
}

// Consume one byte of the same bounded reader, not a second handle or a timed writer.
#[cfg(unix)]
pub(super) fn during_read(
    path: &Path,
    reader: &mut impl Read,
    bytes: &mut Vec<u8>,
) -> io::Result<()> {
    if matches!(CHANGE.get(), Some((Step::DuringRead, _))) {
        assert_eq!(reader.take(1).read_to_end(bytes)?, 1);
        hit(path, Step::DuringRead);
    }
    Ok(())
}

fn rejected_at(step: Step, change: fn(&Path)) {
    let (_tmp, store, path) = fixture();
    let before = pair(&store);
    assert!(CHANGE.replace(Some((step, change))).is_none());
    let result = store.preview_export(&path);
    assert!(CHANGE.take().is_none());
    assert!(pair(&store) == before);
    assert!(matches!(
        result,
        Err(Error::UnsafePath | Error::InvalidData)
    ));
}

fn replace(path: &Path) {
    let modified = path.metadata().unwrap().modified().unwrap();
    fs::rename(path, path.with_extension("original")).unwrap();
    fs::write(path, VALID.replace("First", "Other")).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

#[test]
fn z32_import_same_size_replacement_before_open() {
    rejected_at(Step::BeforeOpen, replace);
}

#[cfg(unix)]
#[test]
fn z32_import_link_swap_to_original_before_open() {
    rejected_at(Step::BeforeOpen, |path| {
        let original = path.with_extension("original");
        fs::rename(path, &original).unwrap();
        std::os::unix::fs::symlink(original, path).unwrap();
    });
}

#[cfg(unix)]
#[test]
fn z32_import_opened_directory_is_not_a_file() {
    rejected_at(Step::BeforeOpen, |path| {
        fs::rename(path, path.with_extension("original")).unwrap();
        fs::create_dir(path).unwrap();
    });
}

#[cfg(unix)]
#[test]
fn z32_import_path_replaced_during_read() {
    rejected_at(Step::DuringRead, replace);
}

#[cfg(unix)]
#[test]
fn z32_import_same_length_write_during_read() {
    rejected_at(Step::DuringRead, |path| {
        fs::write(path, VALID.replace("First", "Other")).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
    });
}

#[cfg(unix)]
fn append_space(path: &Path) {
    use std::io::Write;
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(b" ")
        .unwrap();
}

#[cfg(unix)]
#[test]
fn z32_import_grows_during_read() {
    rejected_at(Step::DuringRead, append_space);
}

#[cfg(unix)]
#[test]
fn z32_import_shrinks_during_read() {
    rejected_at(Step::DuringRead, |path| {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(VALID.len() as u64 - 1)
            .unwrap();
    });
}

#[cfg(unix)]
#[test]
fn z32_import_grows_after_eof() {
    rejected_at(Step::AfterRead, append_space);
}

#[test]
fn z32_import_rejects_multiple_links() {
    let (_tmp, store, path) = fixture();
    let before = pair(&store);
    fs::hard_link(&path, path.with_extension("second")).unwrap();
    let result = store.preview_export(&path);
    assert!(fs::read(&path).unwrap() == VALID.as_bytes());
    assert!(pair(&store) == before);
    assert!(matches!(result, Err(Error::UnsafePath)));
}

#[test]
fn z32_import_malformed_and_limit_preserve_catalog() {
    let (tmp, store, path) = fixture();
    let before = pair(&store);
    assert!(matches!(
        store.preview_export(Path::new("relative")),
        Err(Error::UnsafePath)
    ));
    assert!(matches!(
        store.preview_export(tmp.path()),
        Err(Error::UnsafePath)
    ));
    for bytes in [
        Vec::new(),
        vec![0xff],
        b"{".to_vec(),
        VALID
            .replace("\"version\":1", "\"version\":1,\"version\":1")
            .into_bytes(),
        VALID
            .replace("openai-compatible", "unsupported")
            .into_bytes(),
        VALID.replace("127.0.0.1", "192.0.2.1").into_bytes(),
        VALID.replace("/v1", "/v1?field=value").into_bytes(),
        VALID.replace("\"m\"", "\"\"").into_bytes(),
    ] {
        fs::write(&path, &bytes).unwrap();
        assert!(matches!(
            store.preview_export(&path),
            Err(Error::InvalidData)
        ));
        assert!(fs::read(&path).unwrap() == bytes);
        assert!(pair(&store) == before);
    }
    let future = VALID.replace("\"version\":1", "\"version\":2");
    fs::write(&path, &future).unwrap();
    assert!(matches!(
        store.preview_export(&path),
        Err(Error::UnsupportedVersion)
    ));
    assert!(fs::read(&path).unwrap() == future.as_bytes());
    let mut bytes = VALID.as_bytes().to_vec();
    bytes.resize(2 * 1024 * 1024, b' ');
    fs::write(&path, &bytes).unwrap();
    assert!(store.preview_export(&path).is_ok());
    bytes.push(b' ');
    fs::write(&path, &bytes).unwrap();
    assert!(matches!(
        store.preview_export(&path),
        Err(Error::InvalidData)
    ));
    assert!(fs::read(&path).unwrap() == bytes);
    assert!(pair(&store) == before);
}

#[test]
fn z32_import_confirm_uses_only_reviewed_snapshot_after_source_change() {
    let (_tmp, store, path) = fixture();
    let before = pair(&store);
    let plan = store.preview_export(&path).unwrap();
    assert!(pair(&store) == before);
    replace(&path);
    assert!(matches!(
        store.import_export(&plan, Uuid::new_v4()),
        Err(Error::StaleRevision)
    ));
    assert!(pair(&store) == before);
    assert_eq!(store.import_export(&plan, plan.token).unwrap().len(), 2);
    let data = store.catalog().unwrap();
    assert!(data.providers[0].name == "Existing");
    assert!(data.providers[1].name == "First");
    assert!(data.providers[1].base_url.as_deref() == Some("http://127.0.0.1/v1"));
    assert!(data.providers[1].credential_ref.is_none());
    let committed = pair(&store);
    assert!(matches!(
        store.import_export(&plan, plan.token),
        Err(Error::StaleRevision)
    ));
    assert!(pair(&store) == committed);
    assert!(fs::read(&path).unwrap() == VALID.replace("First", "Other").as_bytes());
    assert!(fs::read(path.with_extension("original")).unwrap() == VALID.as_bytes());
}
