//! Fixed-origin, one-attempt calls to the existing Workspace account and directory service.
use super::{
    Account, HostProof, Issue, Machine, Result, Route, ownership::Other, transport::Endpoint,
};
use reqwest::{
    Client, Method,
    header::{HeaderMap, HeaderValue},
};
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

/// The controller also reports whether some application of the computer is online. That says nothing about this one, so it
/// is not read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Computer {
    id: String,
    identity_version: u64,
    name: String,
    #[serde(default)]
    different_from: Vec<String>,
    #[serde(default)]
    products: Vec<String>,
}

/// What the account's computer list says about this machine. None of it proves which application is running.
pub(super) struct Presence {
    pub name: String,
    pub different: Vec<Other>,
}

/// The recorded application of a managed directory, and the revision a change of that record has to name.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Owner {
    pub host_id: String,
    pub binding_id: String,
    pub revision: u64,
    /// What the application proved to be when it registered. An earlier controller does not say it.
    #[serde(default)]
    pub product: String,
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
    #[serde(default)]
    pub change_id: Option<String>,
    pub online: bool,
    pub computer_name: String,
    #[serde(default)]
    pub owner: Option<Owner>,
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

#[derive(Deserialize)]
struct Challenge {
    challenge: String,
}

/// The only response that ever contains the application proof.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Issued {
    id: String,
    credential: String,
    version: u64,
    identity_version: u64,
}

/// A stable controller code. It selects one of our own messages and is never displayed or logged.
#[derive(Default, Deserialize)]
struct Refusal {
    #[serde(default)]
    code: String,
}
impl Refusal {
    fn read(bytes: &[u8]) -> Self {
        serde_json::from_slice(bytes).unwrap_or_default()
    }
}
/// The proof of this application is missing or withdrawn. The controller answers this before it reads anything else.
const NO_PROOF: &str = "HOST_PROOF_REQUIRED";

/// Keep credential headers out of request diagnostics and reject malformed upstream values.
pub(super) fn secret(value: &str) -> Result<HeaderValue> {
    let mut header = HeaderValue::from_str(value).map_err(|_| Issue::Invalid)?;
    header.set_sensitive(true);
    Ok(header)
}

/// What identifies the login, the computer and the application, for a request as well as for opening a connection.
pub(super) fn proofs(account: Option<&Account>, machine: Option<&Machine>) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    if let Some(user) = account {
        let bearer = Zeroizing::new(format!("Bearer {}", user.token));
        headers.insert("authorization", secret(&bearer)?);
    }
    if let Some(device) = machine {
        headers.insert("x-computer-version", device.identity_version.into());
        headers.insert("x-computer-credential", secret(&device.credential)?);
        if let Some(host) = &device.host {
            headers.insert("x-host-id", secret(&host.id)?);
            headers.insert("x-host-version", host.version.into());
            headers.insert("x-host-credential", secret(&host.credential)?);
        }
    }
    Ok(headers)
}

impl Service {
    fn base(&self, route: Route) -> &str {
        #[cfg(not(test))]
        return route.base();
        #[cfg(test)]
        {
            let _ = route;
            let base = self.loopback.as_deref();
            let base = base.expect("tests must explicitly supply a loopback service");
            assert!(base.starts_with("http://127.0.0.1:"));
            base
        }
    }

    /// Where the same service keeps the connection of this computer open.
    pub(super) fn endpoint(&self, route: Route) -> Option<Endpoint> {
        Endpoint::new(self.base(route))
    }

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
        let base = self.base(route);
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|_| Issue::Offline)?;
        Ok(client
            .request(method, format!("{base}/{endpoint}"))
            .headers(proofs(account, machine)?))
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
        body: Option<Value>,
    ) -> Result<T> {
        let (status, bytes) = self
            .send(route, method, endpoint, account, machine, body)
            .await?;
        match status {
            200 => serde_json::from_slice(&bytes).map_err(|_| Issue::Invalid),
            401 if account.is_none() => Err(Issue::Login),
            401 => Err(Issue::Expired),
            403 if Refusal::read(&bytes).code == NO_PROOF => Err(Issue::Enroll),
            409 => Err(match Refusal::read(&bytes).code.as_str() {
                // The second code follows a lost reply: that record exists, but its credential was shown only once.
                "NAME_EXISTS" | "ALREADY_CREATED_RECOVER" => Issue::Name,
                _ => Issue::Conflict,
            }),
            408 | 500..=599 => Err(Issue::Offline),
            _ => Err(Issue::Rejected),
        }
    }

    /// Ask about directory management as this one application. Its refusals need more than an HTTP status.
    pub(super) async fn manage<T: DeserializeOwned>(
        &self,
        user: &Account,
        device: &Machine,
        step: &str,
        body: Option<Value>,
    ) -> Result<T> {
        let method = if body.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        let endpoint = format!("computers/{}/host/{step}", device.id);
        let (status, bytes) = self
            .send(
                user.route,
                method,
                &endpoint,
                Some(user),
                Some(device),
                body,
            )
            .await?;
        if status == 200 {
            return serde_json::from_slice(&bytes).map_err(|_| Issue::Invalid);
        }
        Err(match (status, Refusal::read(&bytes).code.as_str()) {
            (401, _) => Issue::Expired,
            (403, "ACCOUNT_VERIFY_FAILED") => Issue::Verify,
            (403, NO_PROOF) | (409, "HOST_EXISTS") => Issue::Enroll,
            (404, "NOT_FOUND") => Issue::Unsupported,
            (409 | 410, _) => Issue::Changed,
            (408 | 500..=599, _) => Issue::Offline,
            _ => Issue::Rejected,
        })
    }

    /// Obtain the proof of this application. The controller shows it once and keeps only a digest.
    pub(super) async fn enroll(
        &self,
        user: &Account,
        device: &Machine,
        password: Option<&str>,
    ) -> Result<HostProof> {
        let product = json!({"product": "zonecode"});
        let step: Challenge = self
            .manage(user, device, "challenge", Some(product))
            .await?;
        let mut body = json!({"challenge": step.challenge});
        if let Some(password) = password {
            body["password"] = password.into();
        }
        let issued: Issued = self.manage(user, device, "enroll", Some(body)).await?;
        let host = HostProof {
            id: issued.id,
            computer_id: device.id.clone(),
            identity_version: issued.identity_version,
            version: issued.version,
            credential: issued.credential,
        };
        if !host.valid(device) {
            return Err(Issue::Invalid);
        }
        Ok(host)
    }

    /// Transport one request and return its bounded answer. Status codes are interpreted by the caller.
    async fn send(
        &self,
        route: Route,
        method: Method,
        endpoint: &str,
        account: Option<&Account>,
        machine: Option<&Machine>,
        mut body: Option<Value>,
    ) -> Result<(u16, Zeroizing<Vec<u8>>)> {
        let mut req = self.prepare(route, method, endpoint, account, machine)?;
        if let Some(ref mut json) = body {
            req = req.json(json);
            if let Some(Value::String(password)) = json.get_mut("password") {
                password.zeroize();
            }
        }
        let mut response = req.send().await.map_err(|_| Issue::Offline)?;
        let status = response.status().as_u16();
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response.chunk().await.map_err(|_| Issue::Offline)? {
            if bytes.len() + chunk.len() > 2 * 1024 * 1024 {
                return Err(Issue::Invalid);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((status, bytes))
    }

    /// Authenticate only an explicit email login. Do not remember the password or use a nickname.
    pub async fn login(&self, route: Route, email: String, password: &str) -> Result<Account> {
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
                Some(json!({"kind":"extension","email":email,"password":password})),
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

    /// Only the locally held machine credential's original ID and version may identify this computer. None means that the
    /// complete list has no such computer.
    pub async fn presence(
        &self,
        user: &Account,
        device: &Machine,
        epoch: &super::Epoch,
    ) -> Result<Option<Presence>> {
        let rows: Vec<Computer> = self.list(user, "computers", epoch).await?;
        let Some(computer) = rows
            .iter()
            .find(|c| c.id == device.id && c.identity_version == device.identity_version)
        else {
            return Ok(None);
        };
        let different = rows
            .iter()
            .filter(|c| computer.different_from.contains(&c.id))
            .map(|c| Other::new(&c.id, &c.name, !c.products.is_empty()))
            .collect::<Result<_>>()?;
        Ok(Some(Presence {
            name: computer.name.clone(),
            different,
        }))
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

    /// Change consent without an owner record, one area at a time. The parallel row depends on verified main consent, never
    /// a second confirmation. Do not upload a CLI context, phone task or receiver heartbeat with a directory grant.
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
