//! One profile-wide connection. The webview sees presence, never a vault reference or a key.
use super::{
    Error, Result, SCHEMA, Store, atomic, endpoint, exists, lock, read, system::CredentialRef,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Provider,
    Custom,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Auth {
    Bearer,
    None,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub enabled: bool,
    pub source: Source,
    pub provider_id: Option<Uuid>,
    pub model_id: String,
    pub base_url: String,
    pub auth_mode: Auth,
    pub supports_png: bool,
    pub supports_jpg: bool,
    pub supports_gif: bool,
    pub supports_svg: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            source: Source::Provider,
            provider_id: None,
            model_id: String::new(),
            base_url: String::new(),
            auth_mode: Auth::Bearer,
            supports_png: true,
            supports_jpg: false,
            supports_gif: false,
            supports_svg: false,
        }
    }
}
impl Config {
    pub fn formats(&self) -> Vec<&'static str> {
        [
            (self.supports_png, "png"),
            (self.supports_jpg, "jpg"),
            (self.supports_gif, "gif"),
            (self.supports_svg, "svg"),
        ]
        .into_iter()
        .filter_map(|(on, f)| on.then_some(f))
        .collect()
    }
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Saved {
    schema_version: u32,
    revision: Uuid,
    config: Config,
    // Retained when the user temporarily switches to a catalog provider.
    custom_model: String,
    credential: Option<CredentialRef>,
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub revision: Uuid,
    pub config: Config,
    pub custom_model: String,
    pub has_api_key: bool,
    pub needs_key: bool,
}
#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum KeyAction {
    Keep,
    Replace,
    Delete,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Edit {
    pub expected_revision: Uuid,
    pub config: Config,
    pub key_action: KeyAction,
    pub catalog_revision: Option<Uuid>,
}

pub(crate) struct Connection {
    pub config: Config,
    pub base: String,
    pub key: Option<Zeroizing<Vec<u8>>>,
    pub protocol: super::Protocol,
}
// Separate the independent credential owner from all generated provider UUIDs.
pub(super) const IMAGE_OWNER: Uuid = Uuid::from_u128(0x1bc2a455_1543_4820_a72a_433c0cb6e208);
impl Saved {
    fn view(&self) -> View {
        View {
            revision: self.revision,
            config: self.config.clone(),
            custom_model: self.custom_model.clone(),
            has_api_key: self.credential.is_some_and(CredentialRef::current),
            needs_key: self.credential.is_some_and(|r| !r.current()),
        }
    }
    /// Configuration checks only need the destination and the credential reference.
    /// Resolve the keychain value only when dispatching a paid request.
    fn destination(
        &self,
        store: &Store,
        revision: Option<Uuid>,
        pending: bool,
    ) -> Result<(String, super::Protocol, Option<super::vault::Binding>)> {
        let c = &self.config;
        if c.model_id.is_empty()
            || c.model_id.len() > 512
            || c.model_id.chars().any(char::is_control)
            || c.formats().is_empty()
        {
            return Err(Error::InvalidData);
        }
        let (base, protocol, reference) = match c.source {
            Source::Provider => {
                let provider = store.checked_provider(
                    c.provider_id.ok_or(Error::InvalidReference)?,
                    &c.model_id,
                    revision.ok_or(Error::StaleRevision)?,
                )?;
                let binding = provider
                    .credential_ref
                    .map(|r| r.bind(provider.scope()))
                    .transpose()?;
                (
                    provider.base_url.ok_or(Error::InvalidReference)?,
                    provider.protocol,
                    binding,
                )
            }
            Source::Custom => {
                if c.auth_mode == Auth::Bearer && self.credential.is_none() && !pending {
                    return Err(Error::KeyStore);
                }
                (
                    c.base_url.clone(),
                    super::Protocol::OpenaiCompatible,
                    if c.auth_mode == Auth::Bearer && !pending {
                        self.credential
                            .map(|r| r.bind(super::vault::Scope::image(&c.base_url)))
                            .transpose()?
                    } else {
                        None
                    },
                )
            }
        };
        let mut url = url::Url::parse(&endpoint(&base)?).map_err(|_| Error::InvalidData)?;
        let path = url.path().trim_end_matches('/');
        if [
            "/images/generations",
            "/images/edits",
            "/chat/completions",
            "/responses",
            "/messages",
        ]
        .iter()
        .any(|s| path.ends_with(s))
        {
            return Err(Error::InvalidData);
        }
        if path.is_empty() {
            url.set_path("/v1");
        }
        Ok((
            url.as_str().trim_end_matches('/').to_owned(),
            protocol,
            reference,
        ))
    }
}
impl Store {
    pub(super) fn image_binding_ref(&self) -> Result<Option<super::vault::Binding>> {
        let _guard = lock(&self.image_writer)?;
        if !exists(&self.dir("models")?.join("image-tools.json"), false)? {
            return Ok(None);
        }
        let saved = self.load_images()?;
        saved
            .credential
            .filter(|r| r.current())
            .map(|r| r.bind(super::vault::Scope::image(&saved.config.base_url)))
            .transpose()
    }
    fn load_images(&self) -> Result<Saved> {
        let path = self.dir("models")?.join("image-tools.json");
        if exists(&path, false)? {
            let saved: Saved = read(&path)?;
            if saved.revision.is_nil()
                || saved.credential.is_some_and(|c| !c.belongs_to(IMAGE_OWNER))
                || saved.config.formats().is_empty()
            {
                return Err(Error::InvalidData);
            }
            return Ok(saved);
        }
        let mut config = Config::default();
        if let Some(model) = self.workspace_defaults()?.image {
            config.provider_id = Some(model.provider_id);
            config.model_id = model.model_id;
        }
        Ok(Saved {
            schema_version: SCHEMA,
            revision: Uuid::nil(),
            config,
            custom_model: String::new(),
            credential: None,
        })
    }
    pub fn image_config(&self) -> Result<View> {
        let _guard = lock(&self.image_writer)?;
        Ok(self.load_images()?.view())
    }
    pub(crate) fn image_connection(
        &self,
        revision: Uuid,
        catalog: Option<Uuid>,
    ) -> Result<Connection> {
        let _guard = lock(&self.image_writer)?;
        let saved = self.load_images()?;
        if saved.revision != revision || !saved.config.enabled {
            return Err(Error::StaleRevision);
        }
        let (base, protocol, reference) = saved.destination(self, catalog, false)?;
        drop(_guard);
        let key = reference
            .map(|b| {
                self.require_vault()?;
                self.vault_read(b)
            })
            .transpose()
            .map_err(|_| Error::KeyStore)?;
        Ok(Connection {
            config: saved.config,
            base,
            key,
            protocol,
        })
    }
    /// None is a local check. Some(None) saves without a replacement secret.
    pub fn edit_images(&self, edit: Edit, save: Option<Option<Zeroizing<String>>>) -> Result<View> {
        if edit.key_action == KeyAction::Replace && save.is_some() {
            self.require_vault()?;
        }
        let _guard = lock(&self.image_writer)?;
        let mut next = self.load_images()?;
        let prior_scope = super::vault::Scope::image(&next.config.base_url);
        if next.revision != edit.expected_revision {
            return Err(Error::StaleRevision);
        }
        let mut c = edit.config;
        c.model_id = c.model_id.trim().to_owned();
        if c.formats().is_empty()
            || c.model_id.len() > 512
            || c.model_id.chars().any(char::is_control)
        {
            return Err(Error::InvalidData);
        }
        let old = next.credential;
        let replace = edit.key_action == KeyAction::Replace;
        if c.source == Source::Provider {
            if edit.key_action != KeyAction::Keep {
                return Err(Error::InvalidData);
            }
            c.base_url = next.config.base_url.clone();
            c.auth_mode = next.config.auth_mode;
        } else {
            c.base_url = c.base_url.trim().trim_end_matches('/').to_owned();
            if !c.base_url.is_empty() {
                c.base_url = endpoint(&c.base_url)?.trim_end_matches('/').to_owned();
            }
            if replace && c.auth_mode == Auth::None {
                return Err(Error::InvalidData);
            }
            if edit.key_action == KeyAction::Keep
                && old.is_some()
                && c.base_url != next.config.base_url
            {
                return Err(Error::KeyStore);
            }
            if edit.key_action != KeyAction::Keep {
                next.credential = None;
            }
            next.custom_model = c.model_id.clone();
        }
        next.config = c;
        if next.config.enabled || save.is_none() {
            next.destination(self, edit.catalog_revision, replace)?;
        }
        let Some(secret) = save else {
            return Ok(next.view());
        };
        if secret.is_some() != replace {
            return Err(Error::InvalidData);
        }
        let path = self.dir("models")?.join("image-tools.json");
        next.revision = Uuid::new_v4();
        if let Some(key) = secret {
            if key.is_empty()
                || key.len() > 8192
                || !key.bytes().all(|v| v.is_ascii_graphic())
                || next.config.base_url.is_empty()
            {
                return Err(Error::InvalidData);
            }
            let reference = CredentialRef::new(self, IMAGE_OWNER)?;
            self.vault_save(
                reference.bind(super::vault::Scope::image(&next.config.base_url))?,
                key.as_bytes(),
            )
            .map_err(|_| Error::KeyStore)?;
            next.credential = Some(reference);
        }
        let written = atomic::json(&path, &next).and_then(|staged| {
            if edit.expected_revision.is_nil() {
                staged.create()
            } else {
                staged.replace()
            }
        });
        if let Err(e) = written {
            if e != Error::DurabilityUncertain
                && replace
                && let Some(reference) = next.credential
            {
                reference.remove(self, super::vault::Scope::image(&next.config.base_url))?;
            }
            return Err(e);
        }
        if edit.key_action != KeyAction::Keep
            && let Some(old) = old
        {
            old.remove(self, prior_scope)
                .map_err(|_| Error::DurabilityUncertain)?;
        }
        Ok(next.view())
    }
}
