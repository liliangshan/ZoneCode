//! Fixed-origin, one-attempt calls to the existing Workspace account and directory service.
use super::{Account, Issue, Machine, Result, Route};
use reqwest::{Client, Method, header::HeaderValue};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::time::Duration;
use zeroize::{Zeroize, Zeroizing};

/// Only the native test build can substitute a loopback controller.
#[derive(Default)]
pub(super) struct Service {
    #[cfg(test)]
    pub(super) loopback: Option<String>,
}

/// Exclude the controller's display name: the verified login address is the account label.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Login {
    user_id: String,
    token: String,
    expires_at: u64,
}

/// The catalog's online bit refers to this exact machine version, not whether HTTP was reachable.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Computer {
    id: String,
    identity_version: u64,
    name: String,
    online: bool,
}

/// Ignore all task contents, questions and phone-specific fields in directory listings.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Directory {
    pub computer_id: String,
    pub workspace_path: String,
    pub directory_binding: bool,
    pub chat_area: String,
    pub conversation_id: String,
    pub target: String,
    pub target_version: u64,
    pub online: bool,
    pub status_epoch: String,
    pub computer_name: String,
}

/// Require a complete catalog before deciding that a directory is absent.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<T> {
    items: Vec<T>,
    next_after: String,
}

/// An HTTP 200 without the explicit acknowledgement is not proof of a change.
#[derive(Deserialize)]
struct Ack {
    ok: bool,
}

/// Keep credential headers out of request diagnostics and reject malformed upstream values.
fn secret(value: &str) -> Result<HeaderValue> {
    let mut header = HeaderValue::from_str(value).map_err(|_| Issue::Invalid)?;
    header.set_sensitive(true);
    Ok(header)
}

impl Service {
    /// Build a single request for the configured origin only. The builder owns sensitive headers,
    /// so callers can release the session lock before downloading an image without retaining a login.
    fn prepare(
        &self,
        route: Route,
        method: Method,
        endpoint: &str,
        account: Option<&Account>,
        machine: Option<&Machine>,
    ) -> Result<reqwest::RequestBuilder> {
        #[cfg(not(test))]
        let base = route.base();
        #[cfg(test)]
        let _ = route;
        #[cfg(test)]
        let base = self
            .loopback
            .as_deref()
            .expect("tests must explicitly supply a loopback service");
        #[cfg(test)]
        assert!(base.starts_with("http://127.0.0.1:"));
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|_| Issue::Offline)?;
        let mut req = client.request(method, format!("{base}/{endpoint}"));
        if let Some(user) = account {
            let bearer = Zeroizing::new(format!("Bearer {}", user.token));
            req = req.header("authorization", secret(&bearer)?);
        }
        if let Some(device) = machine {
            req = req
                .header("x-computer-version", device.identity_version)
                .header("x-computer-credential", secret(&device.credential)?);
        }
        Ok(req)
    }

    /// Use only the authenticated computer and the controller's short-lived relay, never a URL,
    /// path or image reference from the viewer. A preview is a response to a separate HTTP request.
    pub(super) fn queue_image(
        &self,
        user: &Account,
        machine: &Machine,
        relay: &str,
        position: Option<usize>,
    ) -> Result<reqwest::RequestBuilder> {
        if relay.len() != 48
            || !relay
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err(Issue::Invalid);
        }
        let (method, part) = match position {
            Some(index @ 0..=4) => (Method::GET, format!("queue-images/{relay}?index={index}")),
            Some(_) => return Err(Issue::Invalid),
            None => (Method::POST, format!("queue-preview/{relay}")),
        };
        self.prepare(
            user.route,
            method,
            &format!("computers/{}/{part}", machine.id),
            Some(user),
            Some(machine),
        )
    }

    /// Send a single JSON request to the selected service. Do not follow redirects or retry mutations.
    async fn request<T: DeserializeOwned>(
        &self,
        route: Route,
        method: Method,
        endpoint: &str,
        account: Option<&Account>,
        machine: Option<&Machine>,
        mut body: Option<Value>,
    ) -> Result<T> {
        let mut req = self.prepare(route, method, endpoint, account, machine)?;
        if let Some(ref mut json) = body {
            req = req.json(json);
            if let Some(Value::String(password)) = json.get_mut("password") {
                password.zeroize();
            }
        }
        let mut response = req.send().await.map_err(|_| Issue::Offline)?;
        match response.status().as_u16() {
            200 => (),
            401 if account.is_none() => return Err(Issue::Login),
            401 => return Err(Issue::Expired),
            409 => return Err(Issue::Conflict),
            408 | 500..=599 => return Err(Issue::Offline),
            _ => return Err(Issue::Rejected),
        }
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response.chunk().await.map_err(|_| Issue::Offline)? {
            if bytes.len() + chunk.len() > 2 * 1024 * 1024 {
                return Err(Issue::Invalid);
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| Issue::Invalid)
    }

    /// Authenticate only an explicit email login. Do not remember the password or use a nickname.
    pub async fn login(
        &self,
        route: Route,
        email: String,
        password: Zeroizing<String>,
    ) -> Result<Account> {
        let email = email.trim().to_owned();
        if !super::valid_email(&email) || password.is_empty() || password.len() > 1024 {
            return Err(Issue::Login);
        }
        let session: Login = self
            .request(
                route,
                Method::POST,
                "auth/login",
                None,
                None,
                Some(json!({"kind":"extension","email":email,"password":password.as_str()})),
            )
            .await?;
        let user = Account {
            route,
            email,
            user_id: session.user_id,
            token: session.token,
            expires_at: session.expires_at,
        };
        if !user.valid() || user.expired() {
            return Err(Issue::Invalid);
        }
        Ok(user)
    }

    /// Traverse all bounded pages without accepting another service URL or repeating a cursor.
    async fn list<T: DeserializeOwned>(
        &self,
        user: &Account,
        endpoint: &str,
        epoch: &super::Epoch,
    ) -> Result<Vec<T>> {
        let mut items = Vec::new();
        let mut path = endpoint.to_string();
        let mut cursors = std::collections::HashSet::new();
        for _ in 0..32 {
            epoch.live()?;
            if user.expired() {
                return Err(Issue::Expired);
            }
            let page: Page<T> = self
                .request(user.route, Method::GET, &path, Some(user), None, None)
                .await?;
            items.extend(page.items);
            if page.next_after.is_empty() {
                return Ok(items);
            }
            if page.next_after.len() > 8192 || !cursors.insert(page.next_after.clone()) {
                return Err(Issue::Invalid);
            }
            path = format!(
                "{endpoint}?after={}",
                percent_encoding::utf8_percent_encode(
                    &page.next_after,
                    percent_encoding::NON_ALPHANUMERIC
                )
            );
        }
        Err(Issue::Invalid)
    }

    /// Read account metadata only. No local directory is sent by a status refresh.
    pub async fn directories(
        &self,
        user: &Account,
        epoch: &super::Epoch,
    ) -> Result<Vec<Directory>> {
        self.list(user, "workspaces", epoch).await
    }

    /// Only the locally held machine credential's original ID and version may identify this computer.
    pub async fn presence(
        &self,
        user: &Account,
        device: &Machine,
        epoch: &super::Epoch,
    ) -> Result<(String, bool)> {
        let rows: Vec<Computer> = self.list(user, "computers", epoch).await?;
        let computer = rows
            .into_iter()
            .find(|c| c.id == device.id && c.identity_version == device.identity_version)
            .ok_or(Issue::Conflict)?;
        Ok((computer.name, computer.online))
    }

    /// Create a fresh computer only after directory confirmation. Never recover or replace a foreign device.
    pub async fn create(&self, user: &Account, name: &str, request: &str) -> Result<Machine> {
        let machine: Machine = self
            .request(
                user.route,
                Method::POST,
                "computers",
                Some(user),
                None,
                Some(json!({"name":name,"requestID":request})),
            )
            .await?;
        if !machine.valid() || machine.name != name {
            return Err(Issue::Invalid);
        }
        Ok(machine)
    }

    /// Change consent only. The parallel row depends on verified main consent, never a second confirmation.
    /// Do not upload a CLI context, phone task or receiver heartbeat with a directory grant.
    pub async fn grant(
        &self,
        user: &Account,
        device: &Machine,
        path: &str,
        binding: &super::routing::Binding,
        allow: bool,
    ) -> Result<()> {
        let main = binding.area == crate::storage::Area::Main;
        let (method, endpoint, body) = if allow {
            (
                Method::POST,
                "workspaces/ensure".to_owned(),
                json!({"computerID":device.id,"workspacePath":path,"directoryBinding":true,"confirmed":main,
                    "chatArea":binding.area,"conversationId":binding.conversation,"target":binding.target,"targetVersion":binding.version}),
            )
        } else if main {
            (
                Method::DELETE,
                format!("computers/{}/workspaces", device.id),
                json!({"workspacePath":path,"chatArea":"main","conversationId":"main"}),
            )
        } else {
            return Err(Issue::Stale);
        };
        let ack: Ack = self
            .request(
                user.route,
                method,
                &endpoint,
                Some(user),
                Some(device),
                Some(body),
            )
            .await?;
        if ack.ok { Ok(()) } else { Err(Issue::Invalid) }
    }

    /// Revoke just the current bearer session; a lost response does not restore local login.
    pub async fn logout(&self, user: &Account) -> Result<()> {
        let ack: Ack = self
            .request(
                user.route,
                Method::POST,
                "auth/logout",
                Some(user),
                None,
                Some(json!({})),
            )
            .await?;
        if ack.ok { Ok(()) } else { Err(Issue::Invalid) }
    }
}
