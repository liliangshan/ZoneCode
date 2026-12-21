use super::*;
use Disposition::*;
use uuid::Uuid;

fn empty() -> Value {
    json!({"taskFlow":true,"flowDone":0,"text":"@LLSCCAI-TASK local request","revision":1})
}
fn create() -> Value {
    json!({"workflow":{"title":"Test","summary":"Local plan","tasks":[
    {"id":"a-0","title":"One","description":"Read plan","status":"pending"},
    {"id":"b-1","title":"Two","description":"Check work","status":"pending"}]},"planningDocumentPath":"docs/plan.md","originalUserPrompt":"local request"})
}
fn update(id: &str, status: &str) -> Value {
    json!({"updates":[{"taskId":id,"status":status}]})
}
fn start(row: &mut Value) {
    let id = Uuid::new_v4();
    claim(row, id).unwrap();
    row["executionId"] = json!(id);
}
fn planned() -> Value {
    let mut row = empty();
    start(&mut row);
    apply(&mut row, CREATE, &create()).unwrap();
    assert!(row["plan"].is_null());
    assert!(apply(&mut row, CREATE, &create()).is_err());
    assert!(apply(&mut row, UPDATE, &update("a-0", "completed")).is_err());
    assert_eq!(checkpoint(&mut row, true).unwrap(), PlanReady);
    assert!(prompt(&row).unwrap().contains("docs/plan.md"));
    row
}
#[test]
fn exact_ids_and_receipts_gate_the_next_turn() {
    assert!(
        !triggered("mail@llsccai-task test")
            && !triggered("@llsccai-tasking")
            && !triggered("测试任务流")
    );
    let mut row = empty();
    start(&mut row);
    let frozen = row.clone();
    let mut invalid = create();
    invalid["workflow"]["tasks"][1]["id"] = json!("a-0");
    assert!(apply(&mut row, CREATE, &invalid).is_err());
    for path in ["../plan.md", "/private/plan.md", "dir\\plan.md"] {
        let mut invalid = create();
        invalid["planningDocumentPath"] = json!(path);
        assert!(apply(&mut row, CREATE, &invalid).is_err());
    }
    assert_eq!(row, frozen);
    assert_eq!(checkpoint(&mut row, true).unwrap(), CreationFailed);
    let mut row = planned();
    start(&mut row);
    for invalid in [
        update("b-1", "completed"),
        update("1", "completed"),
        update("a-0", "blocked"),
        update("a-0", "pending"),
    ] {
        assert!(apply(&mut row, UPDATE, &invalid).is_err());
    }
    apply(&mut row, UPDATE, &update("a-0", "in_progress")).unwrap();
    assert!(apply(&mut row, UPDATE, &update("a-0", "pending")).is_err());
    assert_eq!(checkpoint(&mut row, true).unwrap(), AdvancedState);
    assert_eq!(row["flowDone"], 0);
    start(&mut row);
    assert!(apply(&mut row, UPDATE, &update("a-0", "in_progress")).is_err());
    apply(&mut row, UPDATE, &update("a-0", "completed")).unwrap();
    assert_eq!(row["plan"]["tasks"][0]["status"], "in_progress");
    assert!(apply(&mut row, UPDATE, &update("a-0", "completed")).is_err());
    let mut interrupted = row.clone();
    assert_eq!(checkpoint(&mut interrupted, false).unwrap(), Hold);
    assert_eq!(interrupted["flowDone"], 0);
    assert_eq!(checkpoint(&mut row, true).unwrap(), StepCommitted);
    assert_eq!(row["flowDone"], 1);
    assert!(prompt(&row).unwrap().contains("b-1"));
    start(&mut row);
    assert!(apply(&mut row, UPDATE, &update("a-0", "completed")).is_err());
    apply(&mut row, UPDATE, &update("b-1", "completed")).unwrap();
    assert_eq!(checkpoint(&mut row, true).unwrap(), TaskSettled);
}

#[test]
fn wrong_id_text_and_unchanged_state_share_the_same_three_claims() {
    let mut row = planned();
    start(&mut row);
    apply(&mut row, UPDATE, &update("a-0", "completed")).unwrap();
    assert_eq!(checkpoint(&mut row, true).unwrap(), StepCommitted);
    for n in 0..=3 {
        start(&mut row);
        assert_eq!(row["flowAttempt"]["retriesUsed"], n);
        if n != 1 {
            assert!(
                apply(
                    &mut row,
                    UPDATE,
                    &if n == 2 {
                        update("b-1", "pending")
                    } else {
                        update("2", "completed")
                    }
                )
                .is_err()
            );
        }
        assert_eq!(
            checkpoint(&mut row, true).unwrap(),
            if n == 3 { Exhausted } else { NoProgress }
        );
        assert_eq!(row["flowDone"], 1);
    }
    assert!(claim(&mut row, Uuid::new_v4()).is_err());
    resume(&mut row).unwrap();
    start(&mut row);
    assert_eq!(row["flowAttempt"]["retriesUsed"], 0);
}
