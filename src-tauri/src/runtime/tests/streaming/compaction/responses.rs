//! Exercise a real written compaction. Keep the downstream CLI boundary separate from HTTP.
use super::*;

#[tokio::test]
async fn z64_real_claim_rejects_bad_items_without_losing_the_boundary() {
    for case in [
        "valid",
        "aggregate-null",
        "item-incomplete",
        "wrong-owner",
        "content-kind",
    ] {
        let h = Held::new(V1Response, false).await;
        let session = h.store.session(h.owner.project_id, Area::Main).unwrap();
        let before = session.request_queue().unwrap();
        assert!(!session.queue_pending().unwrap());
        let mut final_frame = json!({"type":"response.completed","response":{"status":"completed","output_text":SUMMARY,"output":[
            {"type":"reasoning","status":"completed","id":"r","summary":[]},
            {"type":"message","id":"m","content":[{"type":"output_text","text":SUMMARY}]}]}});
        let mut part = json!({"type":"response.output_text.delta","output_index":1,"item_id":"m","delta":SUMMARY});
        match case {
            "valid" => (),
            "aggregate-null" => final_frame["response"]["output_text"] = Value::Null,
            "item-incomplete" => {
                final_frame["response"]["output"][0]["status"] = json!("incomplete")
            }
            "wrong-owner" => part["item_id"] = json!("r"),
            _ => {
                part = json!({"type":"response.content_part.done","output_index":0,"item_id":"r","part":{"type":"reasoning_text"}})
            }
        }
        let (wire, early) = h
            .exchange(Some(format!("{OK}data: {part}\n\ndata: {final_frame}\n\n")))
            .await;
        assert!(
            before.fingerprint().unwrap()
                == session.request_queue().unwrap().fingerprint().unwrap()
        );
        let accepted = case == "valid";
        if accepted {
            assert_eq!(early, 0);
            assert!(wire.starts_with("HTTP/1.1 200 "));
            assert_eq!(wire.matches(SUMMARY).count(), 1);
            h.check_attempt(SummaryStage::Boundary, Some(200), None);
        } else {
            assert!(rejection(&wire) && wire.contains("ZC_UPSTREAM"));
            h.check_attempt(
                SummaryStage::Response,
                Some(200),
                Some(ProviderFailure::Upstream),
            );
        }
        let boundary=accepted.then(|| json!({"type":"system","subtype":"compact_boundary","compact_metadata":{"pre_tokens":180000,"post_tokens":1200}}));
        let q = h.terminal(boundary);
        assert_eq!(q.results.len(), 1);
        assert!(q.results[0]["executionId"] == json!(h.owner.execution_id));
        assert_eq!(
            q.results[0]["status"],
            if accepted { "succeeded" } else { "failed" }
        );
        assert!(q.pending_reports.is_empty() && !session.queue_pending().unwrap());
        assert_eq!(locked(&h.slot).flushed[0], 1);
        eprintln!("Z64 claim case={case} accepted={accepted} posts=1 replay=0 frames=1 result=1");
    }
}

#[tokio::test]
async fn z75_real_claim_unlocated_done_is_not_an_aggregate() {
    for (name, location, accepted) in [
        ("absent", None, true),
        ("anonymous", Some(json!({})), false),
        ("id-only", Some(json!({"item_id":"m"})), false),
        (
            "located",
            Some(json!({"item_id":"m","output_index":1,"content_index":0})),
            true,
        ),
    ] {
        let h = Held::new(V1Response, false).await;
        let session = h.store.session(h.owner.project_id, Area::Main).unwrap();
        let before = session.request_queue().unwrap().fingerprint().unwrap();
        let delta = json!({"type":"response.output_text.delta","delta":SUMMARY});
        let end = json!({"type":"response.completed","response":{"status":"completed","output_text":SUMMARY,"output":[
            {"type":"reasoning","id":"r","summary":[]},
            {"type":"message","id":"m","content":[{"type":"output_text","text":SUMMARY}]}]}});
        let mut reply = format!("{OK}data: {delta}\r\n\r\n");
        if let Some(mut done) = location {
            done["type"] = json!("response.output_text.done");
            done["text"] = json!(SUMMARY);
            reply.push_str(&format!("data: {done}\r\n\r\n"));
        }
        reply.push_str(&format!("data: {end}\r\n\r\n"));
        let (wire, early) = h.exchange(Some(reply)).await;
        assert!(before == session.request_queue().unwrap().fingerprint().unwrap());
        if accepted {
            assert_eq!(early, 0);
            assert!(wire.starts_with("HTTP/1.1 200 "));
            assert_eq!(wire.matches(SUMMARY).count(), 1);
            assert_eq!(wire.matches("\"type\":\"message_stop\"").count(), 1);
            assert!(!wire.contains("thinking_delta"));
            h.check_attempt(SummaryStage::Boundary, Some(200), None);
        } else {
            assert!(rejection(&wire) && wire.contains("ZC_UPSTREAM"));
            h.check_attempt(
                SummaryStage::Response,
                Some(200),
                Some(ProviderFailure::Upstream),
            );
        }
        let boundary = accepted.then(||json!({"type":"system","subtype":"compact_boundary","compact_metadata":{"pre_tokens":180000,"post_tokens":1200}}));
        let q = h.terminal(boundary);
        assert_eq!(q.results.len(), 1);
        assert_eq!(
            q.results[0]["status"],
            if accepted { "succeeded" } else { "failed" }
        );
        assert!(q.results[0]["executionId"] == json!(h.owner.execution_id));
        assert!(q.pending_reports.is_empty() && !session.queue_pending().unwrap());
        assert_eq!(locked(&h.slot).flushed[0], 1);
        eprintln!(
            "Z75 claim {name} accepted={accepted} posts=1 frames=1 replay=0 results=1 reports=0"
        );
    }
}
