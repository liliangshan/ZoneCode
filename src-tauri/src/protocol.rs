//! Desktop transport v1. Shared payloads are borrowed unchanged; routing lives outside them.
use serde_json::Value;
use std::sync::LazyLock;

#[cfg(test)]
#[path = "../../tests/protocol.rs"]
mod tests;

static CONTRACT: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../packages/chat-protocol/contract.json"))
        .expect("invalid bundled chat contract")
});

/// A payload is only valid in its declared direction.
#[derive(Clone, Copy)]
pub enum Direction {
    Request,
    Event,
}

/// Short codes cross IPC without echoing chat content.
pub type Checked<T> = Result<T, &'static str>;

/// Reject missing or blank identity fields.
fn id(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

/// Revisions must round-trip through JavaScript without loss of precision.
fn uint(value: &Value) -> bool {
    value.as_u64().is_some_and(|n| n <= 9_007_199_254_740_991)
}

/// Evaluate one required field from the shared manifest.
fn matches_field(value: &Value, rule: &str) -> bool {
    match rule {
        "id" => id(value),
        "uint" => uint(value),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "nullableObject" => value.is_null() || value.is_object(),
        choices => choices.split('|').any(|v| value == v),
    }
}

/// Subscription registration checks the project and area even before the first message.
pub fn check_route(route: &Value) -> Checked<()> {
    if !id(&route["projectId"])
        || !id(&route["subscription"])
        || !matches_field(&route["chatArea"], "main|parallel")
    {
        return Err("INVALID_ROUTE");
    }
    if route["version"] != CONTRACT["version"] {
        return Err("UPDATE_REQUIRED");
    }
    Ok(())
}

/// Validate segment identities before any incremental rendering.
fn segments(value: &Value) -> bool {
    value.as_array().is_some_and(|parts| {
        parts.iter().all(|p| {
            id(&p["id"])
                && id(&p["kind"])
                && p.get("modelRequestId").is_none_or(|req| {
                    id(req) && id(&p["executionId"]) && p.get("requestId").is_none_or(|r| r == req)
                })
        })
    })
}

fn request_usage(m: &Value) -> bool {
    let s = &m["summary"];
    let c = &s["context"];
    let keys = [
        "inputTokens",
        "outputTokens",
        "cacheReadInputTokens",
        "cacheCreationInputTokens",
    ];
    m["usageRevision"] != 0
        && c["requestId"] == m["modelRequestId"]
        && c["executionId"] == m["executionId"]
        && matches_field(&c["origin"], "main|child|compaction")
        && (if c["origin"] == "child" {
            id(&c["parentCallId"])
        } else {
            c.get("parentCallId").is_none()
        })
        && keys
            .iter()
            .all(|k| s.get(*k).is_some_and(|v| v.is_null() || uint(v)))
        && keys.iter().any(|k| uint(&s[*k]))
}

/// Validate an original transcript row, including its optional segments.
fn row(value: &Value) -> bool {
    id(&value["id"])
        && matches_field(&value["role"], "user|assistant|system|tool")
        && value.get("segments").is_none_or(segments)
}

fn fields_only(value: &Value, names: &str) -> bool {
    value.as_object().is_some_and(|map| {
        map.keys()
            .all(|key| names.split_ascii_whitespace().any(|s| s == key))
    })
}

// Structured projections cannot accept legacy render payloads or interactive controls.
fn task_part(p: &Value) -> bool {
    match p["kind"].as_str() {
        Some("text") => {
            fields_only(p, "id kind executionId modelRequestId final text notice")
                && p["text"].is_string()
                && p.get("notice").is_none_or(Value::is_boolean)
                && !(p["notice"] == true && p["final"] == true)
        }
        Some("compaction") => fields_only(p, "id kind executionId modelRequestId final"),
        Some("usage") => {
            let u = &p["usage"];
            fields_only(
                p,
                "id kind executionId modelRequestId final native usage usageRevision origin completedAtMs elapsedMs",
            ) && p["native"] == true
                && p.get("elapsedMs")
                    .is_none_or(|ms| id(&p["modelRequestId"]) && uint(ms))
                && p.get("completedAtMs").is_none_or(|t| {
                    id(&p["modelRequestId"])
                        && t.as_u64()
                            .is_some_and(|ms| (1..=8_640_000_000_000_000).contains(&ms))
                })
                && fields_only(
                    u,
                    "inputTokens outputTokens cacheReadInputTokens cacheCreationInputTokens",
                )
                && u.as_object().is_some_and(|map| {
                    map.len() == 4
                        && map.values().any(uint)
                        && map.values().all(|n| n.is_null() || uint(n))
                })
                && p.get("origin").is_none_or(|o| {
                    matches_field(o, "main|child|compaction") && (p["final"] != true || o == "main")
                })
                && if p.get("modelRequestId").is_some() {
                    uint(&p["usageRevision"]) && p["usageRevision"] != 0
                } else {
                    p.get("usageRevision").is_none()
                }
        }
        Some("tool") => {
            let t = &p["tool"];
            fields_only(
                p,
                "id kind executionId modelRequestId final tool boundary delivery",
            ) && fields_only(
                t,
                "id name status summaryOnly isError imageTokens external call",
            ) && t["summaryOnly"] == true
                && matches_field(
                    &t["name"],
                    "Read|Write|Edit|Bash|Grep|Glob|WebSearch|WebFetch|TodoWrite|NotebookEdit|AskUserQuestion|Agent|Task|Workflow|Tool",
                )
                && matches_field(
                    &t["status"],
                    "pending|running|success|failed|queued|not_run|unknown",
                )
                && t.get("id").is_none_or(id)
                && t.get("call").is_none_or(id)
                && t.get("external").is_none_or(|e| {
                    fields_only(e, "service tool") && id(&e["service"]) && id(&e["tool"])
                })
                && t.get("isError")
                    .is_none_or(|flag| flag.as_bool() == Some(t["status"] == "failed"))
                && p.get("boundary").is_none_or(uint)
                && p.get("delivery").is_none_or(Value::is_boolean)
                && if p["delivery"] == true {
                    t["name"] == "Read"
                        && t["status"] == "success"
                        && t["imageTokens"].as_array().is_some_and(|list| {
                            (1..=16).contains(&list.len())
                                && list.iter().all(|s| {
                                    s.as_str().is_some_and(|token| {
                                        token.len() == 36 && uuid::Uuid::parse_str(token).is_ok()
                                    })
                                })
                        })
                } else {
                    t.get("imageTokens").is_none()
                }
        }
        _ => false,
    }
}

/// A task cannot import another execution's segments or claim a final part
/// from a step which only reached a checkpoint.
fn valid_kept_steps(q: &Value) -> bool {
    let head = &q["items"][0];
    let Some(entries) = q["keptSteps"].as_array() else {
        return false;
    };
    if entries.is_empty()
        || entries.len() > 4096
        || !uint(&q["generation"])
        || q["generation"] == 0
        || q["paused"] != "manual"
        || q["version"] == 0
        || head["state"] != "waiting"
        || !head["executionId"].is_null()
        || !id(&head["displayAnchor"])
        || !head["displayTurn"].as_u64().is_some_and(|t| t <= 1_000_000)
    {
        return false;
    }
    let mut ids = std::collections::HashSet::new();
    let mut prior = 0;
    for k in entries {
        let Some(turn) = k["turn"].as_u64() else {
            return false;
        };
        if !fields_only(k, "format executionId generation turn")
            || k["format"] != 1
            || !id(&k["executionId"])
            || !ids.insert(k["executionId"].as_str())
            || !uint(&k["generation"])
            || k["generation"] == 0
            || k["generation"].as_u64() > q["generation"].as_u64()
            || turn <= prior
            || Some(turn) > head["displayTurn"].as_u64()
        {
            return false;
        }
        prior = turn;
    }
    q.get("keptStep")
        .is_none_or(|one| entries.last() == Some(one))
}

fn valid_task(r: &Value, project: &Value) -> bool {
    let Some(v) = r.get("taskView") else {
        return true;
    };
    let (Some(aliases), Some(parts), Some(anchor)) = (
        v["executionAliases"].as_array(),
        r["segments"].as_array(),
        v["anchorId"].as_str(),
    ) else {
        return false;
    };
    let mut owners = std::collections::HashSet::new();
    let mut ids = std::collections::HashSet::new();
    fields_only(
        v,
        "format projectId queueId itemId anchorId viewRevision elapsedMs executionAliases phase truncated clearTail clearGaps phaseVersion phaseLink",
    ) && v.get("truncated").is_none_or(Value::is_boolean)
        && v["format"] == 1
        && &v["projectId"] == project
        && id(&v["queueId"])
        && id(&v["itemId"])
        && id(&v["anchorId"])
        && r["id"] == format!("cli-reply-{anchor}")
        && r.get("role").is_none_or(|s| s == "assistant")
        && uint(&v["viewRevision"])
        && v["viewRevision"] != 0
        && (v["phase"] != "cleared"
            || (r["pending"] == false
                && v["viewRevision"]
                    .as_u64()
                    .is_some_and(|n| n >= 2_000_000 && n % 1_000_000 == 0)))
        && matches_field(
            &v["phase"],
            "running|betweenSteps|paused|review|succeeded|failed|cancelled|cleared",
        )
        && (v["elapsedMs"].is_null() || uint(&v["elapsedMs"]))
        && (1..=4096).contains(&aliases.len())
        && aliases.iter().all(|a| id(a) && owners.insert(a))
        && v.get("phaseVersion").is_none_or(|n| {
            uint(n)
                && n != 0
                && (v["phase"] == "paused"
                    || (v["phase"] == "review" && v.get("phaseLink").is_some()))
                && r["pending"] == false
                && v["viewRevision"]
                    .as_u64()
                    .is_some_and(|rev| rev >= 1_999_999 && rev % 1_000_000 == 999_999)
        })
        && v.get("phaseLink").is_none_or(|link| {
            v.get("phaseVersion").is_some()
                && fields_only(link, "format executionId generation turn")
                && link["format"] == 1
                && id(&link["executionId"])
                && !owners.contains(&link["executionId"])
                && uint(&link["generation"])
                && link["generation"] != 0
                && link["turn"].as_u64().is_some_and(|turn| {
                    turn <= 1_000_000 && turn > v["viewRevision"].as_u64().unwrap_or(0) / 1_000_000
                })
        })
        && v.get("clearGaps").is_none_or(|gaps| {
            let (Some(start), Some(entries)) = (gaps["start"].as_u64(), gaps["entries"].as_array())
            else {
                return false;
            };
            let end = v["viewRevision"].as_u64().unwrap_or(0) / 1_000_000;
            if v["phase"] != "cleared"
                || v.get("clearTail").is_some()
                || !fields_only(gaps, "format start entries")
                || gaps["format"] != 1
                || !(1..=1_000_000).contains(&start)
                || entries.is_empty()
                || aliases.len() + entries.len() > 4096
                || end > 1_000_001
                || end != start + (aliases.len() + entries.len()) as u64
            {
                return false;
            }
            let mut previous = start - 1;
            let mut seen = owners.clone();
            let first = if entries[0]["ordinal"] == start {
                &entries[0]["executionId"]
            } else {
                &aliases[0]
            };
            first == &v["anchorId"]
                && entries.iter().all(|gap| {
                    let Some(turn) = gap["ordinal"].as_u64() else {
                        return false;
                    };
                    if turn <= previous || turn >= end {
                        return false;
                    }
                    previous = turn;
                    fields_only(gap, "ordinal executionId")
                        && id(&gap["executionId"])
                        && seen.insert(&gap["executionId"])
                })
        })
        && v.get("clearTail").is_none_or(|list| {
            let mut seen = owners.clone();
            v["phase"] == "cleared"
                && aliases[0] == v["anchorId"]
                && list.as_array().is_some_and(|tail| {
                    !tail.is_empty()
                        && aliases.len() + tail.len() <= 4096
                        && v["viewRevision"].as_u64().is_some_and(|rev| {
                            rev <= 1_000_001_000_000
                                && rev / 1_000_000 > (aliases.len() + tail.len()) as u64
                        })
                        && tail.iter().all(|key| id(key) && seen.insert(key))
                })
        })
        && parts.iter().all(|p| {
            id(&p["id"])
                && ids.insert(&p["id"])
                && owners.contains(&p["executionId"])
                && task_part(p)
                && p.get("final").is_none_or(Value::is_boolean)
                && (p["final"] != true
                    || (aliases.last() == Some(&p["executionId"])
                        && v["phase"] == "succeeded"
                        && matches_field(&p["kind"], "text|usage")))
        })
}

/// Batch entries carry no controls. Require active members in queue order and
/// reject any cached count or phase that disagrees with the visible rows.
fn valid_batch(q: &Value, items: &[Value]) -> bool {
    let Some(b) = q.get("batch") else { return true };
    let Some(rows) = b["rows"].as_array() else {
        return false;
    };
    if !fields_only(
        b,
        "format atVersion id phase total completed currentItemId rows",
    ) || b["format"] != 1
        || b["atVersion"] != q["version"]
        || !id(&b["id"])
        || rows.is_empty()
        || b["total"] != rows.len()
    {
        return false;
    }
    let mut active = items
        .iter()
        .filter(|i| i["imageTaskId"].is_null() && i["directOnly"] != true)
        .peekable();
    let head = active.peek().copied();
    let mut seen = std::collections::HashSet::new();
    let mut number = 0;
    let mut completed = 0usize;
    for r in rows {
        if !fields_only(
            r,
            "itemId number title attachmentCount state canReadDetail terminalExecutionId resultPreview previewTruncated",
        ) || r
            .get("terminalExecutionId")
            .is_some_and(|v| r["canReadDetail"] != true || !id(v))
            || !id(&r["itemId"])
            || !seen.insert(&r["itemId"])
            || !uint(&r["number"])
            || r["number"].as_u64().unwrap_or(0) <= number
            || r["title"].as_str().is_none_or(|s| s.chars().count() > 120)
            || !uint(&r["attachmentCount"])
            || !r["canReadDetail"].is_boolean()
            || r.get("resultPreview").is_some_and(|v| {
                r["state"] != "succeeded" || v.as_str().is_none_or(|s| s.chars().count() > 160)
            })
            || r.get("previewTruncated").is_some_and(|v| !v.is_boolean())
        {
            return false;
        }
        number = r["number"].as_u64().unwrap_or(0);
        if let Some(item) = active.next_if(|i| i["itemId"] == r["itemId"]) {
            if r["state"] != item["state"]
                || r["canReadDetail"] != false
                || r.get("resultPreview").is_some()
            {
                return false;
            }
        } else if !matches_field(&r["state"], "succeeded|failed|cancelled|skipped") {
            return false;
        }
        completed += usize::from(r["state"] == "succeeded");
    }
    let phase = match head {
        Some(i) if i["state"] == "unknown" => "review",
        Some(_) if !q["paused"].is_null() => "paused",
        Some(_) => "active",
        None if completed == rows.len() => "succeeded",
        None => "ended",
    };
    active.next().is_none()
        && b.get("currentItemId") == head.map(|i| &i["itemId"])
        && b["completed"] == completed
        && b["phase"] == phase
}

fn valid_history(m: &Value) -> bool {
    let t = &m["target"];
    match m["type"].as_str() {
        Some("taskHistory/cancel") => fields_only(m, "type queryId"),
        Some("taskHistory/list") => {
            fields_only(m, "type queryId snapshotId cursor")
                && (m["cursor"].is_null() || id(&m["cursor"]))
        }
        Some("taskHistory/detail") => {
            fields_only(m, "type queryId target")
                && match t["kind"].as_str() {
                    Some("history") => {
                        fields_only(t, "kind entryId snapshotId")
                            && id(&t["entryId"])
                            && id(&t["snapshotId"])
                    }
                    Some("batch") => {
                        fields_only(t, "kind queueId generation batchId itemId executionId")
                            && uint(&t["generation"])
                            && t["generation"] != 0
                            && ["queueId", "batchId", "itemId", "executionId"]
                                .iter()
                                .all(|k| id(&t[*k]))
                    }
                    _ => false,
                }
        }
        Some("taskHistory/result") if m["state"] == "page" => {
            fields_only(m, "type queryId state rows nextCursor")
                && (m["nextCursor"].is_null() || id(&m["nextCursor"]))
                && m["rows"].as_array().is_some_and(|rows| {
                    rows.len() <= 10
                        && rows.iter().all(|r| {
                            fields_only(
                                r,
                                "entryId chatArea conversation completedAtMs outcome title endedReason",
                            ) && r.get("endedReason").is_none_or(|v| {
                                matches_field(v, "moved|identity|target|revoked|unclear|signedOut|otherAccount|unproven|unknown")
                            }) && id(&r["entryId"])
                                && id(&r["conversation"])
                                && matches_field(&r["chatArea"], "main|parallel")
                                && r["completedAtMs"]
                                    .as_u64()
                                    .is_some_and(|ms| ms <= 8640000000000000)
                                && matches_field(
                                    &r["outcome"],
                                    "succeeded|failed|cancelled|skipped",
                                )
                                && r["title"]
                                    .as_str()
                                    .is_some_and(|s| s.chars().count() <= 120)
                        })
                })
        }
        Some("taskHistory/result") => {
            let d = &m["detail"];
            if !fields_only(m, "type queryId state detail") {
                return false;
            }
            if m["state"] != "ready" {
                return d.is_null();
            }
            let text = |v: &Value| v.as_str().is_some_and(|s| s.chars().count() <= 64000);
            fields_only(
                d,
                "original attachments replies answer truncated missingReplies",
            ) && d.get("missingReplies").is_none_or(|v| v == true)
                && d["truncated"].is_boolean()
                && text(&d["original"])
                && text(&d["answer"])
                && d["replies"].as_array().is_some_and(|rows| {
                    rows.len() <= 200
                        && rows.iter().all(text)
                        && rows
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.chars().count())
                            .sum::<usize>()
                            <= 64000
                })
                && d["attachments"].as_array().is_some_and(|names| {
                    names.len() <= 32
                        && names.iter().all(|v| {
                            id(v)
                                && v.as_str().is_some_and(|s| {
                                    s.chars().count() <= 255
                                        && !s.contains(['/', '\\', ':'])
                                        && !s.chars().any(char::is_control)
                                })
                        })
                })
                && d.to_string().len() <= 1048576
        }
        _ => false,
    }
}

fn valid_flow(s: &Value) -> bool {
    if s.is_null() {
        return true;
    }
    let (Some(tasks), Some(done)) = (s["workflow"]["tasks"].as_array(), s["completed"].as_u64())
    else {
        return false;
    };
    if !fields_only(
        s,
        "queueId itemId revision version completed paused workflow continuation",
    ) || !id(&s["itemId"])
        || !id(&s["queueId"])
        || !uint(&s["revision"])
        || !uint(&s["version"])
        || (!s["paused"].is_null() && !id(&s["paused"]))
        || !fields_only(&s["workflow"], "title summary tasks")
        || !(1..=128).contains(&tasks.len())
        || done > tasks.len() as u64
    {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    for (i, t) in tasks.iter().enumerate() {
        if !fields_only(t, "id title description status")
            || !id(&t["id"])
            || !seen.insert(&t["id"])
            || !id(&t["title"])
            || t.get("description").is_some_and(|v| !v.is_string())
            || !matches_field(
                &t["status"],
                match i.cmp(&(done as usize)) {
                    std::cmp::Ordering::Less => "completed",
                    std::cmp::Ordering::Equal => "pending|in_progress",
                    std::cmp::Ordering::Greater => "pending",
                },
            )
        {
            return false;
        }
    }
    let Some(c) = s.get("continuation") else {
        return true;
    };
    fields_only(c, "stepId retriesUsed reason requiresReview remainingMs")
        && tasks
            .get(done as usize)
            .is_some_and(|t| c["stepId"] == t["id"])
        && c["retriesUsed"].as_u64().is_some_and(|v| v <= 3)
        && matches_field(
            &c["reason"],
            "ready|advance|retry|exhausted|review|hold|maintenance",
        )
        && c["requiresReview"].as_bool() == Some(c["reason"] == "review")
        && (c["reason"] != "exhausted" || (c["retriesUsed"] == 3 && s["paused"] == "noProgress"))
        && (c["reason"] != "retry" || c["retriesUsed"] != 3)
        && c.get("remainingMs").is_none_or(|ms| {
            s["paused"].is_null()
                && matches_field(&c["reason"], "advance|retry")
                && ms.as_u64().is_some_and(|v| v <= 4000)
        })
}

/// Validate nested values which affect message ownership or rendering.
fn valid_todos(s: &Value, project: &Value) -> bool {
    let text = |v: &Value| {
        v.as_str().is_some_and(|s| {
            !s.trim().is_empty() && s.chars().count() <= 500 && !s.chars().any(char::is_control)
        })
    };
    fields_only(
        s,
        "format projectId queueId contextGeneration rebuild revision truncated todos",
    ) && s["format"] == 1
        && s.get("rebuild").is_none_or(|v| uint(v) && v != 0)
        && &s["projectId"] == project
        && id(&s["queueId"])
        && uint(&s["contextGeneration"])
        && uint(&s["revision"])
        && s["revision"] != 0
        && s["truncated"].is_boolean()
        && s["todos"].as_array().is_some_and(|items| {
            items.len() <= 100
                && items.iter().all(|t| {
                    fields_only(t, "content status activeForm")
                        && text(&t["content"])
                        && matches_field(&t["status"], "pending|in_progress|completed")
                        && t.get("activeForm").is_none_or(text)
                })
        })
}

fn body(kind: &str, m: &Value, project: &Value) -> bool {
    if m.get("attachments").is_some_and(|v| !v.is_array())
        || m.get("pending").is_some_and(|v| !v.is_boolean())
    {
        return false;
    }
    match kind {
        "session/init" => m["messages"]
            .as_array()
            .is_some_and(|rows| rows.iter().all(|r| row(r) && valid_task(r, project))),
        "message/append" => row(&m["message"]) && valid_task(&m["message"], project),
        "request/usage" => request_usage(m),
        "message/patch" => segments(&m["segments"]) && valid_task(m, project),
        "queue/submit" => {
            id(&m["text"]) || m["attachments"].as_array().is_some_and(|a| !a.is_empty())
        }
        "queue/continueItem" => {
            fields_only(
                m,
                "type queueId version generation itemId revision executionId",
            ) && m["generation"] != 0
                && m["revision"] != 0
                && m["version"] != 0
        }
        "queue/edit" => m["action"] != "save" || m["text"].is_string(),
        "taskHistory/list" | "taskHistory/detail" | "taskHistory/cancel" | "taskHistory/result" => {
            valid_history(m)
        }
        "nativeTodos/snapshot" => {
            fields_only(m, "type snapshot") && valid_todos(&m["snapshot"], project)
        }
        "taskFlow/status" => valid_flow(&m["snapshot"]),
        "queue/activity" => {
            m["generation"] != 0
                && (if m["activitySeq"] == 0 {
                    m.get("lastModelResponseAtMs").is_none()
                        && m["clockRevision"].as_u64().is_some_and(|r| r > 0)
                } else {
                    m["lastModelResponseAtMs"]
                        .as_u64()
                        .is_some_and(|ms| ms <= 8_640_000_000_000_000)
                })
                && m.get("elapsedMs").is_none_or(uint)
                && m.get("clockRevision").is_none_or(uint)
                && m.get("counting").is_none_or(Value::is_boolean)
                && m.get("waitingFor")
                    .is_none_or(|v| matches_field(v, "question|permission"))
        }
        "queue/snapshot" => {
            let q = &m["snapshot"];
            q.is_null()
                || (id(&q["queueId"])
                    && (q.get("keptSteps").is_none() || valid_kept_steps(q))
                    && q.get("keptStep").is_none_or(|k| {
                        let head = &q["items"][0];
                        q["paused"] == "manual"
                            && q["version"] != 0
                            && head["state"] == "waiting"
                            && head["executionId"].is_null()
                            && id(&head["displayAnchor"])
                            && fields_only(k, "format executionId generation turn")
                            && k["format"] == 1
                            && id(&k["executionId"])
                            && uint(&k["generation"])
                            && k["generation"] != 0
                            && k["generation"] == q["generation"]
                            && head["displayTurn"] == k["turn"]
                            && k["turn"]
                                .as_u64()
                                .is_some_and(|n| (1..=1_000_000).contains(&n))
                    })
                    && q.get("reconnect").is_none_or(Value::is_boolean)
                    && q.get("reread")
                        .is_none_or(|v| *v == true && q["reconnect"] == true)
                    && uint(&q["version"])
                    && q["items"].as_array().is_some_and(|items| {
                        items.iter().all(|item| {
                            id(&item["itemId"])
                                && uint(&item["revision"])
                                && id(&item["state"])
                                && (item["failureReason"].is_null()
                                    || matches_field(
                                        &item["failureReason"],
                                        "attachment|autoContinue",
                                    ))
                        }) && valid_batch(q, items)
                    }))
        }
        "askUser/request" => m["questions"].as_array().is_some_and(|qs| {
            !qs.is_empty()
                && qs.iter().all(|q| {
                    id(&q["question"])
                        && q["options"]
                            .as_array()
                            .is_some_and(|opts| opts.iter().all(|o| id(&o["label"])))
                })
        }),
        "askUser/answers" => m["answers"]
            .as_object()
            .is_some_and(|answers| answers.values().all(Value::is_string)),
        _ => true,
    }
}

/// Decode an envelope against an independently established subscription, not the sender's own claim.
pub fn decode<'a>(frame: &'a Value, direction: Direction, bound: &Value) -> Checked<&'a Value> {
    let route = &frame["route"];
    let validation = check_route(route);
    if validation == Err("INVALID_ROUTE") {
        return Err("INVALID_ROUTE");
    }
    if ["projectId", "chatArea", "subscription"]
        .iter()
        .any(|&key| route[key] != bound[key])
    {
        return Err("STALE_VIEW");
    }
    validation?;
    let side = match direction {
        Direction::Request => "request",
        Direction::Event => "event",
    };
    let m = &frame["message"];
    let kind = m["type"].as_str().ok_or("UNKNOWN_OPERATION")?;
    let rules = CONTRACT[side][kind]
        .as_object()
        .ok_or("UNKNOWN_OPERATION")?;
    if !rules.iter().all(|(key, rule)| {
        m.get(key)
            .is_some_and(|value| matches_field(value, rule.as_str().expect("contract rule")))
    }) || !body(kind, m, &route["projectId"])
    {
        return Err("INVALID_MESSAGE");
    }
    let valid_order = match direction {
        Direction::Request => frame.get("seq").is_none() && frame.get("initial").is_none(),
        Direction::Event => {
            uint(&frame["seq"])
                && frame["seq"] != 0
                && frame.get("initial").is_none_or(|rev| {
                    uint(rev)
                        && CONTRACT["initial"]
                            .as_array()
                            .is_some_and(|types| types.contains(&m["type"]))
                })
        }
    };
    let needs_run = kind == "user/cancel" || (kind == "chat/running" && m["running"] == true);
    if !valid_order
        || (if needs_run {
            !id(&frame["executionId"])
        } else {
            frame.get("executionId").is_some()
        })
    {
        return Err("INVALID_MESSAGE");
    }
    Ok(m)
}

/// Borrow the authoritative state while its owner holds the area's write lock. No local task copy.
pub struct Targets<'a> {
    pub queue: &'a Value,
    pub execution: Option<&'a str>,
    pub question: Option<&'a Value>,
}

impl Targets<'_> {
    /// Resolve queue edits, answers and stops against the current area at dispatch time.
    pub fn authorize<'a>(&self, frame: &'a Value, bound: &Value) -> Checked<&'a Value> {
        let m = decode(frame, Direction::Request, bound)?;
        let kind = m["type"].as_str().ok_or("UNKNOWN_OPERATION")?;
        let q = self.queue;
        let item = |key: &Value| {
            q["items"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| &r["itemId"] == key))
        };
        if kind.starts_with("queue/") && kind != "queue/read" && m["queueId"] != q["queueId"] {
            return Err("QUEUE_CONFLICT");
        }
        match kind {
            "queue/continueItem" => {
                let head = &q["items"][0];
                if self.execution.is_some()
                    || q["canForceContinue"] != true
                    || q["paused"].is_null()
                    || q["generation"] != m["generation"]
                    || q["version"] != m["version"]
                    || head["state"] != "unknown"
                    || head["itemId"] != m["itemId"]
                    || head["revision"] != m["revision"]
                    || head["executionId"] != m["executionId"]
                {
                    return Err("QUEUE_CONFLICT");
                }
            }
            "queue/pause" | "queue/resume" if m["version"] != q["version"] => {
                return Err("QUEUE_CONFLICT");
            }
            "queue/edit" | "queue/pick" | "queue/preview" => {
                let row = item(&m["itemId"])
                    .filter(|row| row["revision"] == m["revision"])
                    .ok_or("QUEUE_CONFLICT")?;
                let editing = row["state"] == "editing" && row["editableHere"] != false;
                let allowed = match kind {
                    "queue/pick" => editing,
                    "queue/preview" => row["attachments"].as_array().is_some_and(|a| {
                        a.iter().any(|file| file["resourceId"] == m["resourceId"])
                    }),
                    _ => match m["action"].as_str() {
                        Some("begin") => row["state"] == "waiting",
                        Some("remove") => matches_field(&row["state"], "waiting|failed"),
                        Some("save" | "cancel") => editing,
                        _ => false,
                    },
                };
                if !allowed {
                    return Err("QUEUE_CONFLICT");
                }
            }
            "askUser/answers" => {
                let question = self
                    .question
                    .filter(|question| {
                        question["requestId"] == m["requestId"] && question["route"] == m["route"]
                    })
                    .ok_or("STALE_QUESTION")?;
                let questions = question["questions"].as_array().ok_or("STALE_QUESTION")?;
                let answers = m["answers"].as_object().ok_or("INVALID_MESSAGE")?;
                if answers.len() != questions.len()
                    || !questions.iter().all(|q| {
                        q["question"]
                            .as_str()
                            .and_then(|s| answers.get(s))
                            .is_some_and(id)
                    })
                {
                    return Err("STALE_QUESTION");
                }
            }
            "user/cancel"
                if self.execution != frame["executionId"].as_str()
                    || !item(&m["queueItemId"])
                        .is_some_and(|row| matches_field(&row["state"], "running|dispatching")) =>
            {
                return Err("STALE_EXECUTION");
            }
            _ => (),
        }
        Ok(m)
    }
}
