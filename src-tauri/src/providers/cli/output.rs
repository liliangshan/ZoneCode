//! One destination for raw and converted CLI events, including the terminal suffix.
use super::{AsyncWrite, AsyncWriteExt, Failure, Result, Value, decode};
use crate::storage::cloud::Transfer;
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};

/// Owned by the caller of the cancellable relay. Buffering is not a write.
/// Both streaming and held responses start with exactly HEADER.
#[derive(Default)]
pub(crate) struct ResponseProgress {
    accepted: usize,
    pub(crate) cli_write_failed: bool,
}

impl ResponseProgress {
    pub(crate) fn started(&self) -> bool {
        self.accepted != 0
    }

    pub(crate) fn headers_complete(&self) -> bool {
        self.accepted >= HEADER.len()
    }
}

pub(super) struct Tracked<'a, W> {
    pub(super) wire: &'a mut W,
    pub(super) progress: &'a mut ResponseProgress,
}

impl<W: AsyncWrite + Unpin> AsyncWrite for Tracked<'_, W> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let status = Pin::new(&mut *this.wire).poll_write(cx, bytes);
        match &status {
            Poll::Ready(Ok(n)) => {
                // Publish each accepted prefix before write_all can suspend again.
                this.progress.accepted =
                    this.progress.accepted.saturating_add(*n).min(HEADER.len());
                this.progress.cli_write_failed |= *n == 0 && !bytes.is_empty();
            }
            Poll::Ready(Err(_)) => this.progress.cli_write_failed = true,
            Poll::Pending => {}
        }
        status
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.get_mut().wire).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.get_mut().wire).poll_shutdown(cx)
    }
}

pub(super) const HEADER: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
// A small input delta can expand to multiple CLI events. Charge the actual encoded bytes.
const SUMMARY_LIMIT: usize = 32 * 1024 * 1024;

pub(super) struct Events<'a> {
    wire: &'a mut (dyn AsyncWrite + Send + Unpin),
    pub(super) hold: bool,
    pending: Vec<u8>,
    compact: bool,
    transfer: Transfer,
    limit: usize,
}
impl<'a> Events<'a> {
    pub(super) fn new(
        wire: &'a mut (dyn AsyncWrite + Send + Unpin),
        compact: bool,
        transfer: Transfer,
    ) -> Self {
        Self {
            wire,
            hold: compact || matches!(transfer, Transfer::Linked(_)),
            compact,
            transfer,
            pending: Vec::new(),
            limit: if compact { SUMMARY_LIMIT } else { usize::MAX },
        }
    }

    pub(super) fn checked_tail(self, text: &str) -> Result<Vec<u8>> {
        if self.compact {
            decode::Decoder::verify_summary(
                self.pending.strip_prefix(HEADER).ok_or(Failure::Invalid)?,
                text,
            )?;
        }
        if let Transfer::Linked(guard) = self.transfer
            && !guard.safe(&self.pending)
        {
            return Err(Failure::Upstream);
        }
        Ok(self.pending)
    }

    /// A later rejection starts with a blank line. It must not dispatch an
    /// incomplete event already sent to the CLI. Reuse the existing tail for
    /// just the open event; complete ordinary events stream without copying.
    pub(super) async fn native(&mut self, parts: [&[u8]; 2], mut boundary: usize) -> Result<()> {
        if self.hold {
            for part in parts {
                self.write(part).await?;
            }
            return Ok(());
        }
        if boundary != 0 && !self.pending.is_empty() {
            self.wire
                .write_all(&self.pending)
                .await
                .map_err(|_| Failure::Network)?;
            self.pending.clear();
        }
        for part in parts {
            let (complete, open) = part.split_at(boundary.min(part.len()));
            boundary -= complete.len();
            self.write(complete).await?;
            self.pending.extend_from_slice(open);
        }
        Ok(())
    }

    pub(super) async fn write(&mut self, bytes: &[u8]) -> Result<()> {
        if !self.hold {
            return self
                .wire
                .write_all(bytes)
                .await
                .map_err(|_| Failure::Network);
        }
        if bytes.len() > self.limit - self.pending.len() {
            return Err(Failure::TooLarge);
        }
        self.pending.extend_from_slice(bytes);
        Ok(())
    }
}

pub(super) async fn emit(out: &mut Events<'_>, v: Value) -> Result<()> {
    let kind = v["type"].as_str().ok_or(Failure::Invalid)?;
    out.write(format!("event: {kind}\ndata: {v}\n\n").as_bytes())
        .await
}

#[tokio::test]
async fn z48_linked_tail_requires_both_checks() {
    use serde_json::json;
    for compact in [true, false] {
        for blocked in [true, false] {
            let mut wire = vec![];
            let guard = Transfer::linked_fixture(if blocked {
                "fixture.invalid"
            } else {
                "other.invalid"
            });
            let mut out = Events::new(&mut wire, compact, guard);
            out.write(HEADER).await.unwrap();
            for frame in [
                json!({"type":"message_start","message":{"id":"a"}}),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"fixture."}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"invalid"}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                json!({"type":"message_stop"}),
            ] {
                emit(&mut out, frame).await.unwrap();
            }
            let tail = out.checked_tail("fixture.invalid");
            assert!(wire.is_empty());
            if blocked {
                assert!(matches!(tail, Err(Failure::Upstream)));
            } else {
                assert!(tail.unwrap().starts_with(HEADER));
            }
        }
    }
}

#[tokio::test]
async fn z65_only_actual_writes_advance_the_header_for_all_modes() {
    use tokio::io::AsyncReadExt;
    for (compact, linked) in [(false, false), (false, true), (true, false), (true, true)] {
        for cap in [1, HEADER.len() - 1, HEADER.len(), HEADER.len() + 8] {
            let (mut pipe, mut reader) = tokio::io::duplex(cap);
            let mut progress = ResponseProgress::default();
            let mut wire = Tracked {
                wire: &mut pipe,
                progress: &mut progress,
            };
            let transfer = if linked {
                Transfer::linked_fixture("other.invalid")
            } else {
                Transfer::Inline
            };
            let payload = concat!(
                "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
                "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"abc\"}}\n\n",
                "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n",
                "data: {\"type\":\"message_stop\"}\n\n"
            ).as_bytes();
            let mut run = Box::pin(async {
                let mut events = Events::new(&mut wire, compact, transfer);
                events.write(HEADER).await.unwrap();
                events.write(payload).await.unwrap();
                let tail = events.checked_tail("abc").unwrap();
                if compact || linked {
                    assert!(!wire.progress.started() && tail.starts_with(HEADER));
                    wire.write_all(&tail).await.unwrap();
                } else {
                    assert!(tail.is_empty());
                }
            });
            std::future::poll_fn(|cx| {
                assert!(run.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            drop(run);
            assert!(progress.started());
            assert_eq!(progress.headers_complete(), cap >= HEADER.len());
            drop(pipe);
            let mut actual = vec![];
            reader.read_to_end(&mut actual).await.unwrap();
            assert!(actual == [HEADER, payload].concat()[..cap]);
        }
        eprintln!("Z65 duplex compact={compact} linked={linked} cuts=4");
    }
}

#[tokio::test]
async fn z48_encoded_limit_includes_header_and_terminal() {
    let mut wire = vec![];
    let mut out = Events::new(&mut wire, true, Transfer::Inline);
    assert_eq!(out.limit, 32 * 1024 * 1024);
    let stop = serde_json::json!({"type":"message_stop"});
    out.limit = HEADER.len() + format!("event: message_stop\ndata: {stop}\n\n").len();
    out.write(HEADER).await.unwrap();
    emit(&mut out, stop.clone()).await.unwrap();
    assert_eq!(out.pending.len(), out.limit);
    assert_eq!(out.write(b"x").await, Err(Failure::TooLarge));
    assert_eq!(emit(&mut out, stop).await, Err(Failure::TooLarge));
    assert_eq!(out.pending.len(), out.limit);
    assert!(wire.is_empty());
}
