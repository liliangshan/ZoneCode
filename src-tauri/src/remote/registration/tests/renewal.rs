//! D10: time is measured from the write, never the receipt. A newer full
//! status, even before its acknowledgement, supersedes a pending heartbeat.
use super::*;

#[tokio::test(start_paused = true)]
async fn only_the_same_unbroken_status_can_be_extended() {
    let (r, target, mut state) = sample();
    let mut hello: Value = serde_json::from_slice(&greeting(true, true)).unwrap();
    hello["batchSyncV1"] = json!(true);
    let negotiated = Negotiated::from_hello(hello.to_string().as_bytes()).unwrap();
    let link = Arc::new(Link::new(r.pin.identity.clone(), negotiated));
    let socket = open(&r, &link);
    let session = Some(Uuid::new_v4());
    let prepare = |s: &State| r.describe(socket, target, s, session, true).unwrap();
    assert!(r.prepare_renewal(socket, &prepare(&state)).is_none());
    let full = r.commit_probe(prepare(&state)).unwrap();
    assert!(r.prepare_renewal(socket, &prepare(&state)).is_none());
    r.registered(socket, &wire(&full)).unwrap();
    let (row, seq) = r.prepare_renewal(socket, &prepare(&state)).unwrap();
    assert_eq!(row["seq"], full["seq"]);
    assert_eq!(row["sessionId"], full["sessionId"]);
    assert_ne!(row["requestId"], full["requestId"]);
    let another = r
        .describe(socket, target, &state, Some(Uuid::new_v4()), true)
        .unwrap();
    assert!(r.prepare_renewal(socket, &another).is_none());
    state.queue_version += 1;
    assert!(r.prepare_renewal(socket, &prepare(&state)).is_none());
    tokio::time::advance(Duration::from_secs(30)).await;
    let sent = Until::after(FRESH);
    tokio::time::advance(Duration::from_secs(30)).await;
    assert!(r.apply_renewal(socket, target, seq, sent).is_some());
    assert_eq!(r.proof_of(Area::Main).2, sent);
    assert!(r.apply_renewal(socket, target, seq, sent).is_none());
    let newer = r.commit_probe(prepare(&state)).unwrap();
    assert!(
        r.apply_renewal(socket, target, seq, Until::after(FRESH))
            .is_none()
    );
    r.registered(socket, &wire(&newer)).unwrap();
    assert!(
        r.apply_renewal(socket, target, seq, Until::after(FRESH))
            .is_none()
    );
    let (_, new_seq) = r.prepare_renewal(socket, &prepare(&state)).unwrap();
    tokio::time::advance(Duration::from_secs(89)).await;
    assert!(r.renewable(socket, target, new_seq));
    let late = Until::after(FRESH);
    tokio::time::advance(Duration::from_secs(1)).await;
    assert!(!r.renewable(socket, target, new_seq));
    assert!(r.apply_renewal(socket, target, new_seq, late).is_none());
    assert!(!r.confirmed(socket, target, 43));
    let full = r.commit_probe(prepare(&state)).unwrap();
    r.registered(socket, &wire(&full)).unwrap();
    assert!(r.confirmed(socket, target, 43));
    r.disconnect(socket);
    assert!(
        r.apply_renewal(socket, target, new_seq, Until::after(FRESH))
            .is_none()
    );
}
