//! Native, single-attempt model transport. No local HTTP listener and no renderer-provided headers.
mod cli;
pub(crate) use cli::{RequestSignal, ResponseProgress};
mod decode;
mod discovery;
pub use discovery::{ModelSource, fetch_models};
pub mod images;
pub mod shortcuts;
#[cfg(test)]
mod tests;
use crate::storage::{Area, AreaPolicy, Effort, Protocol, Provider, Store, endpoint};
mod routing;
use reqwest::{
    Client,
    header::{AUTHORIZATION, HeaderValue},
    redirect::Policy,
};
pub use routing::{BoundRequest, ModelRole};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Errors are deliberately closed: no upstream text, credential material or URL reaches a toast or log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Configuration,
    Credential,
    Network,
    Http(u16),
    ToolUnavailable,
    ToolArguments,
    WriteTarget,
    Invalid,
    Upstream,
    Cancelled,
    TooLarge,
}
type Result<T> = std::result::Result<T, Failure>;

/// A structured tool declaration, not an instruction or permission to execute a tool.
pub struct Tool<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub schema: Value,
}
/// One native input. The selected upstream model and protocol come only from the validated catalog.
pub struct Turn<'a> {
    pub prompt: &'a str,
    pub tools: &'a [Tool<'a>],
    pub stream: bool,
    pub limit: u32,
}
/// The final tool arguments have been reconstructed and validated as an object, never executed here.
#[derive(Debug, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}
/// Missing token counts stay unknown rather than being reported as a zero-cost request.
#[derive(Clone, Default, Debug, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cached: Option<u64>,
    pub cache_write: Option<u64>,
}
/// Final normalized output, returned only after a protocol-specific terminal event.
#[derive(Default, Debug, PartialEq)]
pub struct Answer {
    pub text: String,
    pub calls: Vec<Call>,
    pub usage: Usage,
}

/// One frozen provider destination. Never derive Debug or Serialize on a type holding a secret.
struct Target {
    protocol: Protocol,
    url: String,
    model: String,
    settings: crate::storage::ModelSettings,
    key: Option<Zeroizing<Vec<u8>>>,
}
impl Target {
    fn route_suffix(&self) -> &'static str {
        match self.protocol {
            Protocol::Anthropic => "/messages",
            Protocol::OpenaiCompatible => "/chat/completions",
            Protocol::V1Response => "/responses",
        }
    }

    /// Accept a service root, a versioned base, a proxy prefix or the exact existing route.
    fn route(&self) -> Result<url::Url> {
        let base = endpoint(&self.url).map_err(|_| Failure::Configuration)?;
        let mut url = url::Url::parse(&base).map_err(|_| Failure::Configuration)?;
        let suffix = self.route_suffix();
        let prefix = url.path().trim_end_matches('/');
        // Match the extension: the configured base owns any version or gateway prefix.
        let path = if prefix.ends_with(suffix) {
            prefix.to_owned()
        } else {
            format!("{prefix}{suffix}")
        };
        url.set_path(&path);
        Ok(url)
    }

    /// Build only the selected wire shape; no compatibility fallback or implicit preflight call.
    fn body(&self, turn: &Turn<'_>, effort: Effort) -> Result<Value> {
        if turn.prompt.trim().is_empty()
            || turn.limit == 0
            || turn
                .tools
                .iter()
                .any(|t| t.name.is_empty() || !t.schema.is_object())
        {
            return Err(Failure::Configuration);
        }
        use crate::storage::SamplingMode;
        let settings = &self.settings;
        let mut body = json!({"model":self.model,"stream":turn.stream});
        if matches!(
            settings.sampling_mode,
            SamplingMode::Temperature | SamplingMode::Both
        ) {
            body["temperature"] = settings.temperature.into();
        }
        if matches!(
            settings.sampling_mode,
            SamplingMode::TopP | SamplingMode::Both
        ) {
            body["top_p"] = settings.top_p.into();
        }
        let limit = if settings.max_tokens == 0 {
            turn.limit
        } else {
            turn.limit.min(settings.max_tokens)
        };
        if self.protocol == Protocol::V1Response {
            body["input"] = turn.prompt.into();
            body["max_output_tokens"] = limit.into();
            body["store"] = false.into();
        } else {
            body["messages"] = json!([{"role":"user","content":turn.prompt}]);
            body["max_tokens"] = limit.into();
            if self.protocol == Protocol::OpenaiCompatible && turn.stream {
                body["stream_options"] = json!({"include_usage":true});
            }
        }
        // Automatic reasoning leaves the provider's policy untouched. Never forward local permission flags.
        if effort != Effort::Auto {
            match self.protocol {
                Protocol::Anthropic => {
                    body["output_config"] = if effort == Effort::Xhigh {
                        json!({"effort":"max"})
                    } else {
                        json!({"effort":effort})
                    };
                }
                Protocol::OpenaiCompatible => body["reasoning_effort"] = json!(effort),
                Protocol::V1Response => body["reasoning"] = json!({"effort":effort}),
            }
        }
        if !turn.tools.is_empty() {
            body["tools"]=Value::Array(turn.tools.iter().map(|t|match self.protocol {
                Protocol::Anthropic=>json!({"name":t.name,"description":t.description,"input_schema":t.schema}),
                Protocol::OpenaiCompatible=>json!({"type":"function","function":{"name":t.name,"description":t.description,"parameters":t.schema}}),
                // Responses rewrites a schema without this field to strict mode when it can, which
                // makes every optional argument required. Chat Completions defaults to non-strict.
                Protocol::V1Response=>json!({"type":"function","name":t.name,"description":t.description,"parameters":t.schema,"strict":false}),
            }).collect());
        }
        Ok(body)
    }

    /// Create a single-attempt authenticated request; never forward the CLI's private loopback headers.
    fn post(&self, body: &Value) -> Result<reqwest::RequestBuilder> {
        self.post_to(self.route()?, body)
    }

    /// Only native protocol adapters may select a suffix on the verified provider origin.
    fn post_to(&self, url: url::Url, body: &Value) -> Result<reqwest::RequestBuilder> {
        Ok(self.request(reqwest::Method::POST, url)?.json(body))
    }

    /// Model discovery uses the same authenticated transport, without a generation body.
    fn request(&self, method: reqwest::Method, url: url::Url) -> Result<reqwest::RequestBuilder> {
        let client = Client::builder()
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(|_| Failure::Network)?;
        let mut request = client.request(method, url);
        let anthropic = self.protocol == Protocol::Anthropic;
        if anthropic {
            request = request.header("anthropic-version", "2023-06-01");
        }
        if let Some(key) = &self.key {
            let mut bytes = Zeroizing::new(Vec::new());
            if !anthropic {
                bytes.extend_from_slice(b"Bearer ");
            }
            bytes.extend_from_slice(key);
            let mut value = HeaderValue::from_bytes(&bytes).map_err(|_| Failure::Credential)?;
            value.set_sensitive(true);
            request = if anthropic {
                request.header("x-api-key", value)
            } else {
                request.header(AUTHORIZATION, value)
            };
        }
        Ok(request)
    }

    /// One transport attempt. Cancel while waiting for headers or any subsequent response chunk.
    async fn send(
        &self,
        turn: &Turn<'_>,
        effort: Effort,
        mut cancel: watch::Receiver<bool>,
        mut text: impl FnMut(&str),
    ) -> Result<Answer> {
        if *cancel.borrow() {
            return Err(Failure::Cancelled);
        }
        let request = self.post(&self.body(turn, effort)?)?;
        let transfer = async {
            let mut response = request.send().await.map_err(|_| Failure::Network)?;
            if !response.status().is_success() {
                return Err(Failure::Http(response.status().as_u16()));
            }
            let mut decoder = decode::Decoder::new(self.protocol);
            let mut buffer = Vec::new();
            let mut size = 0usize;
            while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Network)? {
                size += chunk.len();
                if size > 16 * 1024 * 1024 {
                    return Err(Failure::TooLarge);
                }
                if turn.stream {
                    if decoder.feed(&chunk, &mut text)? {
                        break;
                    }
                } else {
                    buffer.extend_from_slice(&chunk);
                }
            }
            if !turn.stream {
                decoder.full(
                    &serde_json::from_slice(&buffer).map_err(|_| Failure::Invalid)?,
                    &mut text,
                )?;
            }
            decoder.finish(turn.tools)
        };
        tokio::select! {biased;
            _=cancel.wait_for(|v|*v)=>Err(Failure::Cancelled),
            result=transfer=>result,
        }
    }
}

/// Resolve a specific enabled provider/model revision. A failed lookup or missing key never changes route.
pub async fn execute(
    store: &Store,
    id: Uuid,
    model: &str,
    revision: Uuid,
    turn: &Turn<'_>,
    cancel: watch::Receiver<bool>,
    on_text: impl FnMut(&str),
) -> Result<Answer> {
    let (p, settings) = store
        .checked_model(id, model, revision)
        .map_err(|_| Failure::Configuration)?;
    Target::bind(store, p, model.into(), settings)?
        .send(turn, Effort::Auto, cancel, on_text)
        .await
}

/// Actual HTTP body offsets, never SSE payloads or request content.
#[cfg(test)]
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum RelayRead {
    Chunk(usize),
    Terminal(usize),
    End(usize),
}

#[cfg(test)]
tokio::task_local! {
    pub(crate) static RELAY_READ: tokio::sync::mpsc::UnboundedSender<RelayRead>;
    static RELAY_TIMEOUT: Duration;
    // Only a length is acknowledged. The test server waits for the decoder, not a TCP write.
    pub(crate) static SSE_PREFIX: tokio::sync::mpsc::UnboundedSender<usize>;
}
