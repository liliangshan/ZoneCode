//! Third-party MCP services. The CLI only ever sees one in-process SDK server.
// Connected step by step; until the manager exists only the tests use these modules.
#![cfg_attr(not(test), allow(dead_code))]

pub(crate) mod catalog;
mod client;
pub mod definition;
mod http;
mod launch;
pub mod manage;
pub(crate) mod manager;
pub mod pool;
pub mod receipts;
pub(crate) mod result;
mod schema;
pub(crate) mod search;
pub mod service;
pub(crate) mod snapshot;
pub(crate) mod stdio;

/// Stable categories. A service's own error text is read separately, after redaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Issue {
    /// The private Node.js environment is missing or has changed.
    Tools,
    /// The requested local executable could not be found or is not executable.
    Executable,
    /// The program could not be started.
    Start,
    /// The service ended or closed its output.
    Exited,
    /// Output that breaks the protocol or its limits.
    Protocol,
    /// The service does not read its input.
    Busy,
    /// This connection has been closed by ZoneCode.
    Closed,
    /// The address or a header is not allowed. Nothing was sent.
    Invalid,
    /// No connection to the remote address. Nothing was sent.
    Offline,
    /// No reply in time. The request may still have been executed.
    Timeout,
    /// HTTP 401 or 403: the token is wrong or lacks permission.
    Denied,
    /// HTTP 404 for a known session. The request was not executed.
    SessionExpired,
    /// Any other HTTP error status. The request may have been executed.
    Status,
    /// The service refused the request with a JSON-RPC error; see the diagnostic.
    Refused,
    /// The service offers only protocol versions that ZoneCode does not support.
    Version,
    /// The service works but offers no tools.
    NoTools,
}

/// Names shown to the model are `mcp__zonecodeMcp__<label>__<tool>`.
pub(crate) const SERVER: &str = "zonecodeMcp";
pub(crate) const PREFIX: &str = "mcp__zonecodeMcp__";
/// Sent as text because two of the three provider protocols drop the error flag.
pub(crate) const UNAVAILABLE: &str =
    "Tool unavailable. It was not run. Use only the tools listed for this turn.";

/// A hallucinated or retired name inside our own namespace can be answered by the tool
/// loop. Every other undeclared name still rejects the whole response.
pub(crate) fn owns(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .is_some_and(|tool| !tool.is_empty())
}
