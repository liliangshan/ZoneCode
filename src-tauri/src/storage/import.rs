//! Explicit v1 export import. Only a projection of provider metadata is eligible for persistence.
use super::*;
use std::io::Read;

/// Only these typed fields are read; credentials, headers and extension task state are never copied.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Export {
    version: u32,
    providers: Vec<Source>,
    current_model: Option<Choice>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Choice {
    provider_id: String,
    model_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    id: String,
    name: String,
    api_type: Protocol,
    base_url: String,
    enabled: Option<bool>,
    models: Vec<Entry>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    #[serde(flatten)]
    fields: std::collections::HashMap<String, serde_json::Value>,
    model_id: String,
    enabled: Option<bool>,
}

/// Immutable preview snapshot. The renderer returns only the token, never an editable catalog.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPlan {
    pub token: Uuid,
    #[serde(skip)]
    revision: Uuid,
    #[serde(skip)]
    pending: Vec<(Provider, Vec<Model>)>,
    #[serde(skip)]
    default: Option<Uuid>,
    pub rows: Vec<Preview>,
}

/// Preview the exact additions, ignored names and eligible default before any local write.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    name: String,
    protocol: Protocol,
    endpoint: String,
    models: Vec<String>,
    duplicate: bool,
    preferred: Option<String>,
}

/// Reject embedded credentials, URLs with query tokens and non-public transport schemes.
pub(crate) fn endpoint(value: &str) -> Result<String> {
    let url = url::Url::parse(value).map_err(|_| Error::InvalidData)?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || (url.scheme() == "http" && local))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host_str().is_none()
        || value.len() > 2048
    {
        return Err(Error::InvalidData);
    }
    Ok(url.to_string())
}

/// Require short, single-line identifiers for names that will appear in the catalog and preview.
pub(super) fn label(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err(Error::InvalidData);
    }
    Ok(value.to_owned())
}

const MAX_EXPORT_BYTES: u64 = 2 * 1024 * 1024;

/// Neither a matching filename nor equal lengths and modification times prove identity.
#[derive(PartialEq, Eq)]
struct ExportStamp {
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    identity: (u32, u32, u32),
    len: u64,
    modified: std::time::SystemTime,
}

#[cfg(unix)]
impl ExportStamp {
    fn from_metadata(meta: fs::Metadata) -> Result<Self> {
        use std::os::unix::fs::MetadataExt;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(Error::UnsafePath);
        }
        Ok(Self {
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
            len: meta.len(),
            modified: meta.modified()?,
        })
    }

    fn named(path: &Path) -> Result<Self> {
        Self::from_metadata(path.symlink_metadata()?)
    }

    fn opened(file: &fs::File) -> Result<Self> {
        Self::from_metadata(file.metadata()?)
    }
}

#[cfg(windows)]
impl ExportStamp {
    fn named(path: &Path) -> Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        };
        // A metadata-only handle supplies the file ID even before we request read access.
        let file = fs::File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        Self::opened(&file)
    }

    fn opened(file: &fs::File) -> Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
        };
        let meta = file.metadata()?;
        let mut info = std::mem::MaybeUninit::uninit();
        // SAFETY: the handle remains live and the output is used only on success.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
            return Err(Error::UnsafePath);
        }
        // SAFETY: the successful call initialized the complete file information.
        let info = unsafe { info.assume_init() };
        if !meta.is_file()
            || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || info.nNumberOfLinks != 1
            || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0)
        {
            return Err(Error::UnsafePath);
        }
        Ok(Self {
            identity: (
                info.dwVolumeSerialNumber,
                info.nFileIndexHigh,
                info.nFileIndexLow,
            ),
            len: meta.len(),
            modified: meta.modified()?,
        })
    }
}

/// Read once, before taking the catalog lock. Confirmation only uses the reviewed projection.
fn read_export(path: &Path) -> Result<Export> {
    if !path.is_absolute() {
        return Err(Error::UnsafePath);
    }
    let selected = ExportStamp::named(path)?;
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        // A link or FIFO substituted after the name check must not redirect or stall the read.
        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    #[cfg(test)]
    checks::hit(path, checks::Step::BeforeOpen);
    let file = options.open(path).map_err(|_| Error::UnsafePath)?;
    let opened = ExportStamp::opened(&file)?;
    if opened != selected {
        return Err(Error::UnsafePath);
    }
    if opened.len > MAX_EXPORT_BYTES {
        return Err(Error::InvalidData);
    }
    let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(opened.len as usize + 1));
    let mut reader = (&file).take(opened.len + 1);
    #[cfg(all(test, unix))]
    checks::during_read(path, &mut reader, &mut bytes)?;
    reader.read_to_end(&mut bytes)?;
    #[cfg(all(test, unix))]
    checks::hit(path, checks::Step::AfterRead);
    if bytes.len() as u64 != opened.len || ExportStamp::opened(&file)? != opened {
        return Err(Error::InvalidData);
    }
    if ExportStamp::named(path)? != opened {
        return Err(Error::UnsafePath);
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::InvalidData)
}

impl Store {
    /// Read at most two MiB from a regular user-picked export. Existing providers and defaults win.
    pub fn preview_export(&self, path: &Path) -> Result<ImportPlan> {
        let source = read_export(path)?;
        if source.version != 1 {
            return Err(Error::UnsupportedVersion);
        }
        let _guard = lock(&self.catalog)?;
        let (revision, data) = self.effective_catalog()?;
        let mut names: HashSet<_> = data
            .providers
            .iter()
            .filter(|p| !p.removed)
            .map(|p| p.name.trim().to_lowercase())
            .collect();
        let mut ids = HashSet::new();
        let mut plan = ImportPlan {
            token: Uuid::new_v4(),
            revision,
            pending: vec![],
            default: None,
            rows: vec![],
        };
        for p in source
            .providers
            .into_iter()
            .filter(|p| p.enabled != Some(false))
        {
            if !ids.insert(label(&p.id)?) {
                return Err(Error::InvalidData);
            }
            let name = label(&p.name)?;
            let endpoint = endpoint(&p.base_url)?;
            let duplicate = !names.insert(name.to_lowercase());
            let mut row = Preview {
                name: name.clone(),
                protocol: p.api_type,
                endpoint: endpoint.clone(),
                models: vec![],
                duplicate,
                preferred: None,
            };
            let id = Uuid::new_v4();
            let mut models = vec![];
            let mut model_ids = HashSet::new();
            for m in p.models.into_iter().filter(|m| m.enabled != Some(false)) {
                let model_id = label(&m.model_id)?;
                if !model_ids.insert(model_id.clone()) {
                    return Err(Error::InvalidData);
                }
                let key = Uuid::new_v4();
                if !duplicate
                    && data.default_model_id.is_none()
                    && source
                        .current_model
                        .as_ref()
                        .is_some_and(|c| c.provider_id == p.id && c.model_id == model_id)
                {
                    plan.default = Some(key);
                    row.preferred = Some(model_id.clone());
                }
                row.models.push(model_id.clone());
                let mut fields = serde_json::Map::new();
                for (field, value) in m.fields {
                    if matches!(
                        field.as_str(),
                        "displayName"
                            | "contextLength"
                            | "maxTokens"
                            | "temperature"
                            | "topP"
                            | "samplingMode"
                            | "cacheMode"
                            | "explicitCache"
                            | "reasoningMode"
                    ) && !value.is_null()
                    {
                        fields.insert(field, value);
                    }
                }
                if !fields.contains_key("contextLength") || fields["contextLength"] == 0 {
                    fields.insert("contextLength".into(), data.default_context_length().into());
                }
                let mut settings: ModelSettings =
                    serde_json::from_value(serde_json::Value::Object(fields))
                        .map_err(|_| Error::InvalidData)?;
                settings.display_name = settings.display_name.trim().to_owned();
                settings.validate()?;
                models.push(Model {
                    disabled: false,
                    settings,
                    id: key,
                    provider_id: id,
                    model_id,
                    enabled: true,
                });
            }
            plan.rows.push(row);
            if !duplicate {
                plan.pending.push((
                    Provider {
                        id,
                        name,
                        removed: false,
                        protocol: p.api_type,
                        base_url: Some(endpoint),
                        enabled: true,
                        credential_ref: None,
                    },
                    models,
                ));
            }
        }
        if plan.rows.is_empty() {
            return Err(Error::InvalidData);
        }
        Ok(plan)
    }

    /// Commit only the catalog revision actually reviewed. No provider network probe or keychain access.
    pub fn import_export(&self, plan: &ImportPlan, token: Uuid) -> Result<Vec<ProviderInput>> {
        let _guard = lock(&self.catalog)?;
        let dir = self.dir("models")?;
        let (revision, mut data) = load(&dir)?;
        if plan.token != token || revision != plan.revision {
            return Err(Error::StaleRevision);
        }
        if plan.pending.is_empty() {
            return Ok(data.visible());
        }
        for (provider, models) in &plan.pending {
            data.providers.push(provider.clone());
            data.models.extend(models.iter().cloned());
        }
        data.default_model_id = data.default_model_id.or(plan.default);
        data.validate()?;
        let visible = data.visible();
        publish(&dir, data)?;
        Ok(visible)
    }
}

#[cfg(test)]
#[path = "tests/import.rs"]
mod checks;

#[cfg(test)]
mod tests {
    use super::*;
    /// Verify independent storage, duplicate handling, token binding and exclusion of private fields.
    #[test]
    fn import_requires_review_and_preserves_original() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("data")).unwrap();
        let export = tmp.path().join("source.json");
        let content=serde_json::to_vec(&serde_json::json!({"version":1,"currentModel":{"providerId":"a","modelId":"m1"},"providers":[
            {"id":"a","name":"Service","apiType":"anthropic","baseUrl":"https://example.org/v1","apiKey":"do-not-copy","models":[{"modelId":"m1"}]},
            {"id":"b","name":"service","apiType":"v1-response","baseUrl":"https://example.org","models":[]}
        ]})).unwrap();
        fs::write(&export, &content).unwrap();
        let plan = store.preview_export(&export).unwrap();
        assert!(plan.rows[1].duplicate);
        assert!(
            !serde_json::to_string(&plan)
                .unwrap()
                .contains("do-not-copy")
        );
        assert!(store.import_export(&plan, Uuid::new_v4()).is_err());
        assert!(store.catalog().unwrap().providers.is_empty());
        assert_eq!(store.import_export(&plan, plan.token).unwrap().len(), 1);
        assert!(store.import_export(&plan, plan.token).is_err());
        let data = store.catalog().unwrap();
        assert_eq!(data.default_model_id, Some(data.models[0].id));
        assert!(data.providers[0].credential_ref.is_none());
        assert!(fs::read(export).unwrap() == content);
        assert!(
            !fs::read_to_string(tmp.path().join("data/models/providers.json"))
                .unwrap()
                .contains("do-not-copy")
        );
        assert!(endpoint("https://user:pass@example.org").is_err());
        assert!(endpoint("https://example.org?key=abc").is_err());
    }
}
