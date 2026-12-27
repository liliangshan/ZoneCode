//! The wire under the one remote connection: TCP, TLS, the WebSocket handshake, one reader and one writer. It presents the
//! headers it is given and reports what came back. Whom to connect, and when to try again, is decided in `hub`.
use super::scheduler::Turn;
use futures_util::{SinkExt, StreamExt, stream::SplitSink, stream::SplitStream};
use reqwest::{Url, header::HeaderMap};
use serde::Deserialize;
use serde_json::Value;
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpStream, lookup_host},
    sync::mpsc,
    task::JoinHandle,
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, crypto::ring, pki_types::ServerName},
};
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{self, Message, Utf8Bytes, client::IntoClientRequest, protocol::WebSocketConfig},
};

/// The controller never sends a larger message. Longer ones are not read to their end.
const MESSAGE: usize = 256 * 1024;
/// Frames that wait for the hub. It only looks at them, so a full queue means that it hangs.
const BACKLOG: usize = 64;
/// Frames of one kind that wait for the writer. Whoever comes later waits outside.
const WAITING: usize = 32;
/// Addresses of one name that are tried in turn.
const ADDRESSES: usize = 4;

/// How long each step may take. Tests use shorter ones.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    /// One address. The next one gets its own time, so a broken IPv6 route does not hide a working IPv4 one.
    pub address: Duration,
    pub tls: Duration,
    /// The controller first asks another connection of this application whether it is alive, for up to seven seconds.
    pub answer: Duration,
    pub greeting: Duration,
    /// The controller sends a Ping every 30 seconds.
    pub silence: Duration,
    pub write: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            address: Duration::from_secs(5),
            tls: Duration::from_secs(10),
            answer: Duration::from_secs(20),
            greeting: Duration::from_secs(10),
            silence: Duration::from_secs(75),
            write: Duration::from_secs(10),
        }
    }
}

/// Why there is no connection, or not any more.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Loss {
    /// Nothing usable answered: no network, no trusted certificate or no WebSocket.
    Unreachable,
    /// The controller refused, with an HTTP status before the connection opened or with a code afterwards (status 0).
    Refused { status: u16, code: String },
    /// The connection was closed, or it broke.
    Closed,
    /// Nothing arrived for too long.
    Silent,
    /// Something arrived that this protocol does not contain.
    Broken,
}
impl Loss {
    /// A refusal on a connection that was already open.
    pub fn code(code: String) -> Self {
        Self::Refused { status: 0, code }
    }
}

/// The socket of a fixed service. Its address contains no secret, because addresses end up in logs.
pub(super) struct Endpoint {
    url: Url,
    tls: Arc<ClientConfig>,
}
impl Endpoint {
    /// `base` is where the same service takes its requests.
    pub fn new(base: &str) -> Option<Self> {
        let mut url = Url::parse(base).ok()?;
        let path = url.path().strip_suffix("/api/v1")?.to_owned();
        url.set_path(&format!("{path}/ws"));
        let scheme = match url.scheme() {
            "https" => "wss",
            // Only a test can supply this. A fixed route is always encrypted.
            "http" if cfg!(test) && url.host_str() == Some("127.0.0.1") => "ws",
            _ => return None,
        };
        url.set_scheme(scheme).ok()?;
        Some(Self {
            url,
            tls: trusted(),
        })
    }

    #[cfg(test)]
    fn trusting(url: &str, tls: ClientConfig) -> Self {
        Self {
            url: Url::parse(url).unwrap(),
            tls: Arc::new(tls),
        }
    }
}

/// The public roots built into this application. A certificate that the system or a proxy was told to accept is not enough.
fn trusted() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let roots = webpki_roots::TLS_SERVER_ROOTS.iter().cloned();
        Arc::new(client(RootCertStore::from_iter(roots)))
    });
    config.clone()
}

/// The same cryptography as for the requests. Its library advises against it because it lacks a post-quantum key exchange.
/// Both have to change together.
#[allow(deprecated)]
fn client(roots: RootCertStore) -> ClientConfig {
    let mut config = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("the provider supports the default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config
}

trait Wire: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Wire for T {}

/// Open a verified stream to the service itself. As for its requests, there is no proxy and no redirect.
async fn reach(endpoint: &Endpoint, limits: &Limits) -> Result<Box<dyn Wire>, Loss> {
    let url = &endpoint.url;
    let host = url.host_str().ok_or(Loss::Unreachable)?;
    let port = url.port_or_known_default().ok_or(Loss::Unreachable)?;
    let found = timeout(limits.address, lookup_host((host, port))).await;
    let Ok(Ok(addresses)) = found else {
        return Err(Loss::Unreachable);
    };
    let mut open = None;
    for address in addresses.take(ADDRESSES) {
        if let Ok(Ok(stream)) = timeout(limits.address, TcpStream::connect(address)).await {
            open = Some(stream);
            break;
        }
    }
    let stream = open.ok_or(Loss::Unreachable)?;
    let _ = stream.set_nodelay(true);
    if url.scheme() == "ws" {
        return Ok(Box::new(stream));
    }
    let name = ServerName::try_from(host.to_owned()).map_err(|_| Loss::Unreachable)?;
    let handshake = TlsConnector::from(endpoint.tls.clone()).connect(name, stream);
    match timeout(limits.tls, handshake).await {
        Ok(Ok(stream)) => Ok(Box::new(stream)),
        _ => Err(Loss::Unreachable),
    }
}

/// What came in, in its order. After `Lost` nothing follows.
#[derive(Debug)]
pub(super) enum Incoming {
    Frame(Utf8Bytes),
    /// The answer to the question with this number.
    Answer(u32),
    Lost(Loss),
}

/// One open WebSocket. Its reader and writer live in one task, and dropping this value ends both and the TCP connection.
pub(super) struct Socket {
    incoming: mpsc::Receiver<Incoming>,
    /// Questions and the goodbye. They overtake everything else.
    control: mpsc::Sender<Message>,
    exit: Exit,
    task: JoinHandle<()>,
}
impl Drop for Socket {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Socket {
    /// Everything that arrives, up to and including the end.
    pub async fn next(&mut self) -> Incoming {
        let next = self.incoming.recv().await;
        next.unwrap_or(Incoming::Lost(Loss::Closed))
    }

    /// Ask whether the other side is still there. Only the answer with the same number counts: other messages may have
    /// been waiting here since before the computer slept.
    pub fn ask(&self, number: u32) {
        // A full queue already waits for a slow network. Its writer notices that by itself.
        let mark = number.to_be_bytes().to_vec();
        let _ = self.control.try_send(Message::Ping(mark.into()));
    }

    /// The way out for all other frames.
    pub fn exit(&self) -> Exit {
        self.exit.clone()
    }

    /// Say goodbye, so the controller ends the permissions now instead of after its own timeout.
    pub async fn close(mut self, within: Duration) {
        let goodbye = async {
            let _ = self.control.send(Message::Close(None)).await;
            while !matches!(self.next().await, Incoming::Lost(_)) {}
        };
        let _ = timeout(within, goodbye).await;
    }
}

/// Something to say, decided at the last moment. `None` if there is nothing to say any more.
pub(super) type Thought = Box<dyn FnOnce() -> Option<Value> + Send>;

/// The way out for everything but questions and the goodbye. What to say is decided right before it is written. So a frame
/// describes the present, and numbers reach the wire in the order in which they were given out.
#[derive(Clone)]
pub(super) struct Exit([mpsc::Sender<Thought>; 5]);
impl Exit {
    /// Every frame needs a turn, and it is used up when the frame is written. `decide` runs in the writer and must not wait
    /// for anything, because everybody else is behind it. Returns false if the connection has ended.
    pub async fn say(
        &self,
        turn: Turn,
        decide: impl FnOnce() -> Option<Value> + Send + 'static,
    ) -> bool {
        let lane = &self.0[turn.kind() as usize];
        let thought = move || {
            let frame = decide()?;
            turn.spend();
            Some(frame)
        };
        lane.send(Box::new(thought)).await.is_ok()
    }
}

/// The writer's end of it, with one line for each kind of frame. On a slow network the most important one goes first,
/// however long the others have been waiting.
pub(super) struct Lines([mpsc::Receiver<Thought>; 5]);
impl Lines {
    pub async fn next(&mut self) -> Option<Thought> {
        let [control, registration, write, read, sync] = &mut self.0;
        tokio::select! {
            biased;
            Some(thought) = control.recv() => Some(thought),
            Some(thought) = registration.recv() => Some(thought),
            Some(thought) = write.recv() => Some(thought),
            Some(thought) = read.recv() => Some(thought),
            Some(thought) = sync.recv() => Some(thought),
            else => None,
        }
    }
}

pub(super) fn lines() -> (Exit, Lines) {
    let ends = [(); 5].map(|()| mpsc::channel(WAITING));
    let exit = ends.each_ref().map(|(exit, _)| exit.clone());
    (Exit(exit), Lines(ends.map(|(_, line)| line)))
}

/// Try once. The headers contain the whole identity; they are never repeated to another address or after a redirect.
pub(super) async fn connect_once(
    endpoint: &Endpoint,
    headers: HeaderMap,
    limits: Limits,
) -> Result<Socket, Loss> {
    let mut request = endpoint
        .url
        .as_str()
        .into_client_request()
        .map_err(|_| Loss::Unreachable)?;
    request.headers_mut().extend(headers);
    let stream = reach(endpoint, &limits).await?;
    let config = WebSocketConfig::default()
        .read_buffer_size(16 * 1024)
        .write_buffer_size(0)
        .max_write_buffer_size(2 * MESSAGE)
        .max_message_size(Some(MESSAGE))
        .max_frame_size(Some(MESSAGE));
    let handshake = client_async_with_config(request, stream, Some(config));
    let (stream, _) = match timeout(limits.answer, handshake).await {
        Ok(Ok(open)) => open,
        Ok(Err(tungstenite::Error::Http(response))) => return Err(refusal(&response)),
        _ => return Err(Loss::Unreachable),
    };
    let (sink, source) = stream.split();
    let (events, incoming) = mpsc::channel(BACKLOG);
    let (control, urgent) = mpsc::channel(4);
    let (exit, queue) = lines();
    let task = tokio::spawn(async move {
        let loss = tokio::select! {
            loss = read_loop(source, &events, limits) => loss,
            loss = write_loop(sink, urgent, queue, limits) => loss,
        };
        let _ = events.send(Incoming::Lost(loss)).await;
    });
    Ok(Socket {
        incoming,
        control,
        exit,
        task,
    })
}

/// Read the code from a short JSON body, whole or as one chunk. Without it the status has to do.
fn refusal(response: &tungstenite::http::Response<Option<Vec<u8>>>) -> Loss {
    #[derive(Deserialize)]
    struct Body {
        code: String,
    }
    let body = response.body().as_deref().unwrap_or_default();
    let start = body.iter().position(|b| *b == b'{');
    let end = body.iter().rposition(|b| *b == b'}');
    let code = start
        .zip(end)
        .and_then(|(from, to)| serde_json::from_slice::<Body>(body.get(from..=to)?).ok())
        .map_or(String::new(), |b| b.code);
    Loss::Refused {
        status: response.status().as_u16(),
        code,
    }
}

/// The only reader. A Ping is answered by the library as soon as the next message is read, so nothing here may wait long.
async fn read_loop(
    mut source: SplitStream<WebSocketStream<Box<dyn Wire>>>,
    events: &mpsc::Sender<Incoming>,
    limits: Limits,
) -> Loss {
    loop {
        let event = match timeout(limits.silence, source.next()).await {
            Err(_) => return Loss::Silent,
            Ok(Some(Ok(Message::Text(text)))) => Incoming::Frame(text),
            Ok(Some(Ok(Message::Pong(mark)))) => match <[u8; 4]>::try_from(&mark[..]) {
                Ok(number) => Incoming::Answer(u32::from_be_bytes(number)),
                Err(_) => continue,
            },
            Ok(Some(Ok(Message::Ping(_)))) => continue,
            Ok(None | Some(Ok(Message::Close(_)))) => return Loss::Closed,
            Ok(Some(Ok(Message::Binary(_) | Message::Frame(_)))) => return Loss::Broken,
            Ok(Some(Err(tungstenite::Error::Capacity(_) | tungstenite::Error::Protocol(_)))) => {
                return Loss::Broken;
            }
            Ok(Some(Err(_))) => return Loss::Closed,
        };
        if !matches!(timeout(limits.write, events.send(event)).await, Ok(Ok(()))) {
            return Loss::Closed;
        }
    }
}

/// The only writer. It ends when the network does not take a message in time. After a goodbye it leaves the end to the
/// reader, because closing first could discard what the other side has not read yet.
async fn write_loop(
    mut sink: SplitSink<WebSocketStream<Box<dyn Wire>>, Message>,
    mut urgent: mpsc::Receiver<Message>,
    mut queue: Lines,
    limits: Limits,
) -> Loss {
    loop {
        let message = tokio::select! {
            biased;
            Some(message) = urgent.recv() => message,
            Some(decide) = queue.next() => match decide() {
                Some(frame) => Message::text(frame.to_string()),
                None => continue,
            },
            else => break,
        };
        let last = message.is_close();
        if !matches!(timeout(limits.write, sink.send(message)).await, Ok(Ok(()))) {
            return Loss::Closed;
        }
        if last {
            break;
        }
    }
    std::future::pending().await
}

#[cfg(test)]
mod tests;
