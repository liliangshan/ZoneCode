use super::*;

const NOW: i64 = 1_800_000_000_000;

fn planned(args: Value) -> Result<Wakeup> {
    plan(&args, (Uuid::new_v4(), Area::Main, Uuid::new_v4()), NOW)
}

#[test]
fn a_plan_needs_a_prompt_and_a_time() {
    let job =
        planned(json!({"prompt":" look ","delaySeconds":90.5,"at":null,"reason":" "})).unwrap();
    assert_eq!((job.prompt.as_str(), job.reason), ("look", None));
    assert_eq!((job.fire_at, job.remaining), (NOW + 90_500, 1));
    let job = planned(json!({"prompt":"x","at":show(NOW + 5000),"delaySeconds":1})).unwrap();
    assert_eq!(job.fire_at, NOW + 5000);
    let job =
        planned(json!({"prompt":"x","delaySeconds":1,"repeatCount":3.7,"intervalSeconds":60}))
            .unwrap();
    assert_eq!((job.remaining, job.interval_ms), (3, Some(60_000)));
    for bad in [
        json!({"delaySeconds":1}),
        json!({"prompt":"  ","delaySeconds":1}),
        json!({"prompt":7,"delaySeconds":1}),
        json!({"prompt":"x".repeat(PROMPT_LIMIT + 1),"delaySeconds":1}),
        json!({"prompt":"x"}),
        json!({"prompt":"x","delaySeconds":0}),
        json!({"prompt":"x","delaySeconds":-1}),
        json!({"prompt":"x","delaySeconds":"5"}),
        json!({"prompt":"x","delaySeconds":1e300}),
        json!({"prompt":"x","delaySeconds":1,"repeatCount":2}),
        json!({"prompt":"x","delaySeconds":1,"repeatCount":0,"intervalSeconds":1}),
        json!({"prompt":"x","at":show(NOW - 3_600_000)}),
        json!({"prompt":"x","at":"9999-01-01T00:00:00Z"}),
        json!({"prompt":"x","at":"tomorrow"}),
    ] {
        assert!(planned(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn times_are_read_with_and_without_an_offset() {
    let noon = moment("2026-01-31T12:00:00Z").unwrap();
    assert_eq!(noon, 1_769_860_800_000);
    for same in [
        "2026-01-31T20:00:00+08:00",
        "2026-01-31T20:00+0800",
        "2026-01-31 07:00:00.000-05",
    ] {
        assert_eq!(moment(same), Some(noon), "{same}");
    }
    assert_eq!(moment(&show(noon)), Some(noon));
    assert_eq!(moment(&show(noon)[..19]), Some(noon));
    for bad in [
        "",
        "2026-01-31",
        "2026-02-30T00:00:00Z",
        "2026-01-31T25:00Z",
        "2026-01-31T12:00:00+99:00",
        "2026-01-31T12:00:00+é",
        "2026-01-31T12:00:00.xZ",
        "2026-01-31T1:00Z",
    ] {
        assert_eq!(moment(bad), None, "{bad}");
    }
}

#[test]
fn the_message_names_its_origin_in_every_language() {
    let mut job = planned(json!({"prompt":"look","delaySeconds":1})).unwrap();
    assert_eq!(
        message(&job, 1),
        format!("[定时唤醒 id={}｜一次性触发]\n\nlook", job.id)
    );
    job.remaining = 3;
    job.round = 2;
    for language in 0..COPY.len() {
        let text = message(&job, language);
        assert!(text.contains(&format!("{PREFIX}{CANCEL} {{\"id\":\"{}\"}}", job.id)));
        assert!(text.ends_with("\n\nlook") && !text.contains("{n}") && !text.contains("{m}"));
    }
    // The last round has nothing left to stop.
    job.remaining = 1;
    assert!(!message(&job, 0).contains(CANCEL));
}

#[test]
fn receipts_keep_prompts_private() {
    let job = planned(json!({"prompt":"secret plan","reason":"why","delaySeconds":1})).unwrap();
    let text = listed(vec![job.clone()], None, job.conversation_id, NOW);
    assert!(text.contains("secret plan") && text.contains("why"));
    let text = listed(vec![job.clone()], Some(vec![]), job.conversation_id, NOW);
    assert!(!text.contains("secret plan") && !text.contains("why"));
}
