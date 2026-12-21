//! Queue images travel over bounded HTTP requests for an already verified controller frame.
//! A relay authorizes positions only. Neither its identifier nor an input locator reaches storage.
use super::*;

const MISSING: &str = "INPUT_IMAGE_UNAVAILABLE";
const INVALID: &str = "INVALID_IMAGE";
const MAX_IMAGE: usize = 2 * 1024 * 1024;

/// A request may mix retained photos with uploads. Never accept native names, local IDs or URLs.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Source {
    Upload {
        #[serde(rename = "ref")]
        reference: String,
    },
    Retain {
        #[serde(rename = "resourceId")]
        handle: String,
    },
}

/// An HTTP preview is not a queue mutation, and cannot be converted to a read of another item.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Preview {
    op: String,
    queue_id: String,
    item_id: Uuid,
    item_revision: u64,
    resource_id: String,
}

/// Parse the controller's date/hash reference without making the date part of a local path.
/// The service owns calendar expiry; a matching durable receipt still works after that expiry.
fn content_hash(reference: &str) -> Option<&str> {
    let (date, hash) = reference.split_once('/')?;
    let date_ok = date.len() == 10
        && date.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 4 | 7) {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    (date_ok
        && hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
    .then_some(hash)
}

/// Reject noncanonical or non-image handles rather than interpreting them as local paths.
fn valid_handle(handle: &str) -> bool {
    handle.strip_suffix(".jpg").is_some_and(|key| {
        Uuid::parse_str(key).is_ok_and(|id| !id.is_nil() && id.to_string() == key)
    })
}

/// Read no more than the per-image limit even when the server omits Content-Length.
async fn download(request: reqwest::RequestBuilder) -> std::result::Result<Vec<u8>, &'static str> {
    let mut response = request.send().await.map_err(|_| MISSING)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(MISSING);
    }
    if response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        != Some("image/jpeg")
        || response
            .content_length()
            .is_some_and(|n| n > MAX_IMAGE as u64)
    {
        return Err(INVALID);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| MISSING)? {
        if chunk.len() > MAX_IMAGE - bytes.len() {
            return Err(INVALID);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

impl Registration {
    /// Recheck the original login and socket between downloads. A logout while waiting for a JPEG
    /// fences both the next download and the final commit without waiting for the transfer to finish.
    fn photo_authorized(&self, store: &Store, state: &Session, a: &Access) -> bool {
        self.socket == Some(a.socket)
            && a.lease.live()
            && Instant::now() < a.deadline
            && Pin::read(store, state, a.target.project_id).as_ref() == Ok(&self.pin)
    }

    /// Resolve every requested image before publishing a single shared submission or replacement.
    /// Keep the original indices for mixed lists: a retained image also consumes a relay position.
    pub(super) async fn with_photos(
        &self,
        office: &Office,
        store: &Store,
        runtime: &Runtimes,
        a: &Access,
        f: &Frame,
    ) -> Reply {
        if f.kind != "queue.request"
            || !f.question_id.is_empty()
            || !f.selections.is_empty()
            || !f.notes.is_empty()
        {
            return Err("INVALID_REQUEST");
        }
        let mut payload = f.queue.clone();
        let fields = payload.as_object_mut().ok_or("INVALID_REQUEST")?;
        if fields.remove("queueId") != Some(json!(a.queue_id())) {
            return Err("QUEUE_CONFLICT");
        }
        let list = fields.remove("images").ok_or(INVALID)?;
        if !list.as_array().is_some_and(|v| v.len() <= 5) {
            return Err(INVALID);
        }
        let sources: Vec<Source> = serde_json::from_value(list).map_err(|_| INVALID)?;
        // The relay omits an empty caption. Only a nonempty replacement list can mean an
        // image-only turn; a missing field on a text edit must not erase the previous caption.
        if !sources.is_empty() {
            fields.entry("prompt").or_insert_with(|| json!(""));
        }
        let op: Intent = serde_json::from_value(payload).map_err(|_| "INVALID_REQUEST")?;
        let editing = match &op {
            Intent::Submit {
                submission_id,
                draft_revision,
                ..
            } if identifier(submission_id) && *draft_revision <= MAX_SAFE => false,
            Intent::Save { .. } => true,
            _ => return Err("INVALID_REQUEST"),
        };
        let mut hashes = Vec::new();
        for source in &sources {
            match source {
                Source::Upload { reference } => {
                    hashes.push(content_hash(reference).ok_or(INVALID)?.to_owned())
                }
                Source::Retain { handle } if editing && valid_handle(handle) => (),
                _ => return Err(INVALID),
            }
        }
        if let Some(receipt) = runtime.photo_check(store, a, &op, &hashes)? {
            return Ok(receipt);
        }
        let mut photos = Photos::default();
        for (index, source) in sources.into_iter().enumerate() {
            match source {
                Source::Retain { handle } => photos.retain(handle)?,
                Source::Upload { reference } => {
                    let request = {
                        let state = office.session.lock().await;
                        if !self.photo_authorized(store, &state, a) {
                            return Err("STALE_TARGET");
                        }
                        let (user, device) = credentials(&state).map_err(|_| "STALE_TARGET")?;
                        office
                            .service
                            .queue_image(user, device, &f.relay_id, Some(index))
                            .map_err(|_| INVALID)?
                    };
                    let bytes = tokio::time::timeout_at(a.deadline.into(), download(request))
                        .await
                        .map_err(|_| MISSING)??;
                    photos.push(content_hash(&reference).ok_or(INVALID)?.to_owned(), bytes)?;
                }
            }
        }
        let state = office.session.lock().await;
        if !self.photo_authorized(store, &state, a) {
            return Err("STALE_TARGET");
        }
        match op {
            Intent::Submit {
                submission_id,
                draft_revision,
                prompt,
            } => runtime.shared_send(
                store,
                a,
                submission_id,
                draft_revision,
                prompt,
                Origin::Mobile(photos),
            ),
            Intent::Save { .. } => runtime.shared_edit(store, a, op, Some(photos)),
            _ => Err("INVALID_REQUEST"),
        }
    }
}

impl Preview {
    pub(super) fn current(&self, store: &Store, runtime: &Runtimes, a: &Access) -> bool {
        runtime.shared_preview_current(
            store,
            a,
            self.item_id,
            self.item_revision,
            &self.resource_id,
        )
    }
}

/// An unavailable preview is an empty JPEG response to the original one-use relay. Never return
/// the bytes in queue.reply, or fall back to another file, another revision or another endpoint.
pub(super) fn preview(
    store: &Store,
    runtime: &Runtimes,
    a: &Access,
    f: &Frame,
) -> (Vec<u8>, Option<Preview>) {
    serde_json::from_value::<Preview>(f.queue.clone())
        .ok()
        .filter(|p| {
            p.op == "preview"
                && p.queue_id == a.queue_id()
                && valid_handle(&p.resource_id)
                && f.question_id.is_empty()
                && f.selections.is_empty()
                && f.notes.is_empty()
                && (1..=MAX_SAFE).contains(&p.item_revision)
        })
        .and_then(|p| {
            runtime
                .shared_preview(store, a, p.item_id, p.item_revision, &p.resource_id)
                .ok()
                .map(|bytes| (bytes, Some(p)))
        })
        .unwrap_or_default()
}

pub(super) async fn send_preview(
    request: reqwest::RequestBuilder,
    a: &Access,
    bytes: Vec<u8>,
) -> Result<()> {
    if !a.lease.live() || Instant::now() >= a.deadline {
        return Err(Issue::Stale);
    }
    let send = request
        .header("content-type", "image/jpeg")
        .body(bytes)
        .send();
    let response = tokio::time::timeout_at(a.deadline.into(), send)
        .await
        .map_err(|_| Issue::Offline)?
        .map_err(|_| Issue::Offline)?;
    if response.status() != reqwest::StatusCode::NO_CONTENT {
        return Err(Issue::Rejected);
    }
    Ok(())
}
