//! Calls that were sent and whose result never reached the conversation. A record is saved
//! before a request is sent and removed once the CLI continues with the real result, so
//! whatever is left after a stop or a crash may have taken effect. It holds no arguments.
use super::{PREFIX, catalog::Target, search};
use crate::storage::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const FILE: &str = "calls.json";
const OLD: &str = "calls.old.json";
const SIZE: usize = 1024 * 1024;
/// The oldest go first. Nobody continues a conversation this many lost calls later.
const KEPT: usize = 500;
const NOTED: usize = 20;

/// A conversation without its content: the local key and how often it was reset.
pub(crate) type Conversation = (Uuid, u64);

/// The model reads this in place of whatever the CLI wrote into its history.
pub(crate) const UNKNOWN: &str = "The request was sent, but its result is unknown. It may have taken effect. Do not repeat it. Check the actual state first.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Receipt {
    pub id: String,
    pub service: String,
    pub tool: String,
    pub conversation: Conversation,
    /// Seconds since 1970.
    pub at: u64,
    /// What the user found out: whether it took effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
}

/// One call the user still has to look into.
#[derive(Debug, PartialEq, Serialize)]
pub struct Lost {
    pub id: String,
    pub service: String,
    pub tool: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<CredentialReview>,
}

/// Native review metadata only. No target, credential name, response or fabricated timestamp.
#[derive(Debug, PartialEq, Serialize)]
pub struct CredentialReview {
    pub area: crate::storage::Area,
    pub execution: Uuid,
    pub stage: &'static str,
}

const APPLIED: &str =
    "The result was lost, but the user has checked it: the call took effect. Do not repeat it.";
const FAILED: &str = "The result was lost, but the user has checked it: the call did not take effect. It may be run again if it is still needed.";

fn verdict(checked: Option<bool>) -> &'static str {
    match checked {
        None => UNKNOWN,
        Some(true) => APPLIED,
        Some(false) => FAILED,
    }
}

/// None if the file cannot be read or written.
fn change<T>(
    store: &Store,
    project: Uuid,
    edit: impl FnOnce(&mut Vec<Receipt>) -> (bool, T),
) -> Option<T> {
    store
        .mcp_space(project, |space| {
            let data = space.read(None, FILE, SIZE).ok()?;
            let mut rows = match data.as_deref().map(serde_json::from_slice) {
                None => Vec::new(),
                Some(Ok(rows)) => rows,
                Some(Err(_)) => {
                    // Kept for inspection. A damaged record must not block every later call.
                    space.rename(FILE, OLD).ok()?;
                    Vec::new()
                }
            };
            let (changed, value) = edit(&mut rows);
            if changed {
                let data = serde_json::to_vec(&rows).ok()?;
                space.write(None, FILE, &data).ok()?;
            }
            Some(value)
        })
        .ok()?
}

/// False means that nothing could be saved, so nothing may be sent.
pub(crate) fn begin(
    store: &Store,
    project: Uuid,
    id: &str,
    target: &Target,
    conversation: Conversation,
) -> bool {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    change(store, project, |rows| {
        rows.retain(|row| row.id != id);
        rows.push(Receipt {
            id: id.to_owned(),
            service: target.label.clone(),
            tool: target.tool.clone(),
            conversation,
            at,
            checked: None,
        });
        let extra = rows.len().saturating_sub(KEPT);
        rows.drain(..extra);
        (true, ())
    })
    .is_some()
}

/// Calls without a known result, newest first. `active` ones are still being worked on.
pub(crate) fn lost(store: &Store, project: Uuid, active: &HashSet<String>) -> Vec<Lost> {
    let rows = change(store, project, |rows| (false, std::mem::take(rows))).unwrap_or_default();
    rows.into_iter()
        .rev()
        .filter(|row| row.checked.is_none() && !active.contains(&row.id))
        .map(|row| Lost {
            id: row.id,
            service: row.service,
            tool: row.tool,
            at: Some(row.at),
            credential: None,
        })
        .collect()
}

/// Keep the record with the user's answer, because the CLI's history still says "rejected".
/// False if there is no such call or nothing could be saved.
pub(crate) fn check(store: &Store, project: Uuid, id: &str, applied: bool) -> bool {
    let mark = |rows: &mut Vec<Receipt>| {
        let row = rows.iter_mut().find(|row| row.id == id);
        let found = row.map(|row| row.checked = Some(applied)).is_some();
        (found, found)
    };
    change(store, project, mark).unwrap_or(false)
}

/// Remove calls whose result is known. A failure leaves them listed, which is the safe side.
pub(crate) fn settle(store: &Store, project: Uuid, known: &HashSet<String>) {
    if known.is_empty() {
        return;
    }
    change(store, project, |rows| {
        let before = rows.len();
        rows.retain(|row| !known.contains(&row.id));
        (rows.len() != before, ())
    });
}

fn parts<'a>(body: &'a Value, kind: &'a str) -> impl Iterator<Item = &'a Value> {
    body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|message| message["content"].as_array())
        .flatten()
        .filter(move |part| part["type"] == kind)
}

/// Tool results in one request.
pub(crate) fn answered(body: &Value) -> impl Iterator<Item = &str> {
    parts(body, "tool_result").filter_map(|part| part["tool_use_id"].as_str())
}

/// The CLI records a stopped call as rejected, which invites the model to repeat it. Give every
/// such result the same text in every request. `known` are results that really arrived.
///
/// If the CLI ended before it wrote a call down, its history does not have it at all. The
/// returned note names those calls. It stays the same until another one is lost.
pub(crate) fn correct(
    store: &Store,
    project: Uuid,
    body: &mut Value,
    known: &HashSet<String>,
    conversation: Option<Conversation>,
) -> Option<String> {
    let calls: HashMap<String, String> = parts(body, "tool_use")
        .filter_map(|part| {
            let mut name = part["name"].as_str()?.strip_prefix(PREFIX)?.to_owned();
            if name == search::CALL {
                name = search::real_name(&part["input"])[PREFIX.len()..].to_owned();
            }
            Some((part["id"].as_str()?.to_owned(), name))
        })
        .collect();
    settle(store, project, known);
    let rows = change(store, project, |rows| (false, std::mem::take(rows)))?;
    let missing: Vec<_> = rows
        .iter()
        .filter(|row| {
            Some(row.conversation) == conversation
                && !known.contains(&row.id)
                && !calls.contains_key(&row.id)
        })
        .map(|row| {
            let state = match row.checked {
                None => "unknown",
                Some(true) => "checked by the user: took effect",
                Some(false) => "checked by the user: did not take effect",
            };
            json!([row.service, row.tool, state]).to_string()
        })
        .collect();
    let note = (!missing.is_empty()).then(|| {
        let last = &missing[missing.len().saturating_sub(NOTED)..];
        format!(
            "Earlier in this conversation, third-party tool calls were sent that are missing from the history because the app ended. A call whose state is unknown may have taken effect. Do not repeat it. Check the actual state first. [service, tool, state]: {}",
            last.join(", ")
        )
    });
    let unknown: HashMap<_, _> = rows
        .iter()
        .filter(|row| {
            // Some providers reuse short IDs, so the service has to match as well.
            !known.contains(&row.id)
                && calls.get(&row.id).is_some_and(|name| {
                    name.strip_prefix(&row.service)
                        .is_some_and(|rest| rest.starts_with("__"))
                })
        })
        .map(|row| (row.id.as_str(), verdict(row.checked)))
        .collect();
    if unknown.is_empty() {
        return note;
    }
    let messages = body["messages"].as_array_mut().into_iter().flatten();
    for part in messages
        .filter_map(|message| message["content"].as_array_mut())
        .flatten()
    {
        if part["type"] == "tool_result"
            && let Some(text) = part["tool_use_id"].as_str().and_then(|id| unknown.get(id))
        {
            part["content"] = json!([{ "type": "text", "text": text }]);
            part["is_error"] = true.into();
        }
    }
    note
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::manage::tests::desk;
    use super::*;
    use std::fs;

    const HERE: Option<Conversation> = Some((Uuid::nil(), 3));

    fn target() -> Target {
        Target {
            label: "db".into(),
            tool: "write".into(),
            saved: String::new(),
        }
    }

    fn ids(items: &[&str]) -> HashSet<String> {
        items.iter().map(ToString::to_string).collect()
    }

    fn history() -> Value {
        let call = |id: &str, name: &str| json!({"type":"tool_use","id":id,"name":name,"input":{}});
        let result = |id: &str| json!({"type":"tool_result","tool_use_id":id,"content":"rejected","cache_control":{"type":"ephemeral"}});
        let name = "mcp__zonecodeMcp__db__write";
        json!({"messages":[
            {"role":"user","content":"go"},
            {"role":"assistant","content":[call("lost",name),call("fine",name),
                call("other","mcp__zonecodeMcp__db2__write"),call("read","Read")]},
            {"role":"user","content":[result("lost"),result("fine"),result("other"),result("read")]}
        ]})
    }

    #[test]
    fn only_lost_calls_are_rewritten_and_always_the_same_way() {
        let d = desk();
        let file = d.root.join("work/.LLSOAI/zonecode-mcp/calls.json");
        let plain = history();
        let mut body = history();
        assert!(correct(&d.store, d.project, &mut body, &ids(&[]), HERE).is_none());
        assert_eq!(body, plain);
        assert!(!file.exists());

        for id in ["lost", "fine", "other", "read"] {
            // The built-in tool only shares its ID with a call made in another conversation.
            let at = if id == "read" { 9 } else { 3 };
            assert!(begin(&d.store, d.project, id, &target(), (Uuid::nil(), at)));
        }
        let saved = fs::read_to_string(&file).unwrap();
        let rows: Vec<Receipt> = serde_json::from_str(&saved).unwrap();
        assert_eq!((rows.len(), rows[0].tool.as_str()), (4, "write"));

        assert!(correct(&d.store, d.project, &mut body, &ids(&["fine"]), HERE).is_none());
        let parts = &body["messages"][2]["content"];
        assert_eq!(parts[0]["content"][0]["text"], UNKNOWN);
        assert_eq!(parts[0]["is_error"], true);
        assert_eq!(parts[0]["cache_control"]["type"], "ephemeral");
        for at in 1..4 {
            assert_eq!(parts[at], plain["messages"][2]["content"][at]);
        }
        assert_eq!(body["messages"][1], plain["messages"][1]);
        // The same bytes with every later request, also without knowing about the good one.
        let mut again = history();
        assert!(correct(&d.store, d.project, &mut again, &ids(&[]), HERE).is_none());
        assert_eq!(again.to_string(), body.to_string());
        assert!(answered(&body).eq(["lost", "fine", "other", "read"]));
    }

    #[test]
    fn a_call_missing_from_history_is_named_in_its_own_conversation_only() {
        let d = desk();
        let note = |body: &mut Value, known: &[&str], at| {
            correct(&d.store, d.project, body, &ids(known), at)
        };
        let mut body = json!({"messages":[{"role":"user","content":"go on"}]});
        assert!(note(&mut body, &[], HERE).is_none());
        assert!(begin(&d.store, d.project, "gone", &target(), HERE.unwrap()));
        let text = note(&mut body, &[], HERE).unwrap();
        assert!(text.contains(r#"["db","write","unknown"]"#) && text.contains("Do not repeat it"));
        assert_eq!(note(&mut body, &[], HERE), Some(text));
        assert_eq!(
            body,
            json!({"messages":[{"role":"user","content":"go on"}]})
        );
        // Another conversation, the same one after a reset, and a subagent.
        for other in [Some((Uuid::max(), 3)), Some((Uuid::nil(), 4)), None] {
            assert!(note(&mut body, &[], other).is_none());
        }
        assert!(note(&mut body, &["gone"], HERE).is_none());
    }

    #[test]
    fn a_lost_call_is_found_inside_call_tool() {
        let d = desk();
        assert!(begin(&d.store, d.project, "one", &target(), HERE.unwrap()));
        for tool in ["db__write", "mcp__zonecodeMcp__db__write"] {
            let mut body = json!({"messages":[
                {"role":"assistant","content":[{"type":"tool_use","id":"one","name":"mcp__zonecodeMcp__call_tool",
                    "input":{"tool_name":tool,"arguments":{}}}]},
                {"role":"user","content":[{"type":"tool_result","tool_use_id":"one","content":"rejected"}]}]});
            assert!(correct(&d.store, d.project, &mut body, &ids(&[]), HERE).is_none());
            assert_eq!(
                body["messages"][1]["content"][0]["content"][0]["text"],
                UNKNOWN
            );
        }
    }

    #[test]
    fn the_users_answer_replaces_the_warning_but_stays_in_place() {
        let d = desk();
        for id in ["lost", "gone"] {
            assert!(begin(&d.store, d.project, id, &target(), HERE.unwrap()));
        }
        let listed = |active: &[&str]| -> Vec<String> {
            let rows = lost(&d.store, d.project, &ids(active));
            rows.into_iter().map(|row| row.id).collect()
        };
        assert_eq!(listed(&[]), ["gone", "lost"]);
        assert_eq!(listed(&["gone"]), ["lost"]);
        assert!(!check(&d.store, d.project, "other", true));
        assert!(check(&d.store, d.project, "lost", false));
        assert!(check(&d.store, d.project, "gone", true));
        assert!(listed(&[]).is_empty());
        for _ in 0..2 {
            let mut body = history();
            let note = correct(&d.store, d.project, &mut body, &ids(&[]), HERE).unwrap();
            assert!(note.contains("checked by the user: took effect"));
            let part = &body["messages"][2]["content"][0];
            assert_eq!(part["content"][0]["text"], FAILED);
        }
    }

    #[test]
    fn the_record_is_bounded_and_a_damaged_one_is_set_aside() {
        let d = desk();
        let read = || change(&d.store, d.project, |rows| (false, rows.clone())).unwrap();
        assert!(begin(
            &d.store,
            d.project,
            "first",
            &target(),
            HERE.unwrap()
        ));
        assert!(begin(
            &d.store,
            d.project,
            "first",
            &target(),
            HERE.unwrap()
        ));
        assert_eq!(read().len(), 1);
        let many: Vec<_> = (0..KEPT)
            .map(|n| json!({"id":n.to_string(),"service":"db","tool":"w","at":0,"conversation":HERE}))
            .collect();
        let dir = d.root.join("work/.LLSOAI/zonecode-mcp");
        fs::write(dir.join(FILE), serde_json::to_vec(&many).unwrap()).unwrap();
        assert!(begin(&d.store, d.project, "new", &target(), HERE.unwrap()));
        assert_eq!(read().len(), KEPT);
        assert_eq!(
            (read()[0].id.as_str(), read()[KEPT - 1].id.as_str()),
            ("1", "new")
        );

        fs::write(dir.join(FILE), "damaged").unwrap();
        assert!(begin(&d.store, d.project, "next", &target(), HERE.unwrap()));
        assert_eq!(read().len(), 1);
        assert_eq!(fs::read_to_string(dir.join(OLD)).unwrap(), "damaged");

        // Nothing is sent if it cannot be recorded first.
        fs::remove_file(dir.join(FILE)).unwrap();
        fs::create_dir(dir.join(FILE)).unwrap();
        assert!(!begin(
            &d.store,
            d.project,
            "never",
            &target(),
            HERE.unwrap()
        ));
    }
}
