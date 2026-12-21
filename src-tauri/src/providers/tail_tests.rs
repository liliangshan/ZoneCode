//! The same complete entity, including the post-terminal bytes, is supplied at every split.
use super::*;
use decode::Decoder;

#[path = "tail_tests/relay.rs"]
mod relay;

const TEXT: &str = "摘要-α";
const DONE: &str = "data: [DONE]\n\n";
const NOTE: &str = ": keepalive\n: 注释\n\n";

fn data(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn stream_parts(p: Protocol) -> (String, String) {
    match p {
        Anthropic => (
            data(json!({"type":"message_start","message":{"id":"m1"}}))
                + &data(
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                )
                + &data(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":TEXT}}),
                )
                + &data(json!({"type":"content_block_stop","index":0}))
                + &data(json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}})),
            data(json!({"type":"message_stop"})),
        ),
        OpenaiCompatible => (
            data(json!({"choices":[{"delta":{"content":TEXT},"finish_reason":"stop"}]}))
                + &data(json!({"choices":[],"usage":{"completion_tokens":7}})),
            DONE.into(),
        ),
        V1Response => {
            let part = json!({"type":"output_text","text":TEXT});
            let item = json!({"type":"message","status":"completed","content":[part]});
            (
                data(json!({"type":"response.output_text.delta","delta":TEXT}))
                    + &data(json!({"type":"response.output_text.done","text":TEXT}))
                    + &data(json!({"type":"response.output_item.done","item":item})),
                data(
                    json!({"type":"response.completed","response":{"status":"completed","output":[item],"output_text":TEXT}}),
                ),
            )
        }
    }
}

struct Case {
    name: &'static str,
    bytes: Vec<u8>,
    // End of the first complete terminal, or end of input for a missing terminal.
    split: usize,
    expected: Result<()>,
}

fn cases(p: Protocol, crlf: bool) -> Vec<Case> {
    let (prefix, end) = stream_parts(p);
    let full = prefix.clone() + &end;
    let mut all = vec![];
    let frame = |s: &str| {
        if crlf {
            s.replace('\n', "\r\n")
        } else {
            s.to_owned()
        }
    };
    let mut add = |name, base: &str, suffix: &str, expected| {
        let mut bytes = if crlf {
            vec![0xef, 0xbb, 0xbf]
        } else {
            Vec::new()
        };
        bytes.extend(frame(base).as_bytes());
        let split = bytes.len();
        bytes.extend(frame(suffix).as_bytes());
        all.push(Case {
            name,
            bytes,
            split,
            expected,
        });
    };
    add("plain", &full, "", Ok(()));
    add("space", &full, " \t\n\n  ", Ok(()));
    add("comments", &full, NOTE, Ok(()));
    add("colon", &full, ": data: [DONE]\n", Ok(()));
    add("duplicate", &full, &end, Err(Failure::Upstream));
    add("second", &full, &full, Err(Failure::Upstream));
    add(
        "error",
        &full,
        "event: error\ndata: {}\n\n",
        Err(Failure::Upstream),
    );
    add(
        "refusal",
        &full,
        &data(json!({"type":"response.refusal.delta"})),
        Err(Failure::Upstream),
    );
    add(
        "tool",
        &full,
        &data(json!({"type":"response.function_call_arguments.delta"})),
        Err(Failure::Upstream),
    );
    add("more", &full, &prefix, Err(Failure::Upstream));
    add(
        "after-comment",
        &full,
        &(NOTE.to_owned() + "data: {}\n\n"),
        Err(Failure::Upstream),
    );
    add("partial-data", &full, "data: {", Err(Failure::Upstream));
    add(
        "partial-comment",
        &full,
        ": not closed",
        Err(Failure::Invalid),
    );
    add(
        "hidden-field",
        &full,
        ": note\rdata: {}\n\n",
        Err(Failure::Upstream),
    );
    add("second-bom", &full, "\u{feff}\n", Err(Failure::Upstream));
    add("no-terminal", &prefix, "", Err(Failure::Invalid));
    add(
        "cut-terminal",
        &full[..full.len() - 1],
        "",
        Err(Failure::Invalid),
    );
    add(
        "blank",
        &full.replace(TEXT, "　"),
        "",
        Err(Failure::Upstream),
    );
    match p {
        Anthropic => add(
            "unclosed",
            &full.replace(&data(json!({"type":"content_block_stop","index":0})), ""),
            "",
            Err(Failure::Upstream),
        ),
        OpenaiCompatible => {
            add(
                "no-stop",
                &(data(json!({"choices":[{"delta":{"content":TEXT}}]})) + DONE),
                "",
                Err(Failure::Invalid),
            );
            add(
                "post-usage",
                &full,
                &data(json!({"choices":[],"usage":{"completion_tokens":7}})),
                Err(Failure::Upstream),
            );
        }
        V1Response => {
            add("done-after-completed", &full, DONE, Err(Failure::Upstream));
            add(
                "done-not-completed",
                &(prefix.clone() + DONE),
                "",
                Err(Failure::Invalid),
            );
            add(
                "mismatch",
                &(prefix + &end.replace(TEXT, "other")),
                "",
                Err(Failure::Upstream),
            );
        }
    }
    all
}

fn decode<'a>(p: Protocol, chunks: impl Iterator<Item = &'a [u8]>) -> Result<()> {
    let mut decoder = Decoder::summary_stream(p);
    let mut visible = String::new();
    for chunk in chunks {
        decoder.feed(chunk, &mut |s| visible.push_str(s))?;
    }
    let answer = decoder.finish(&[])?;
    assert!(answer.text == TEXT && visible == TEXT && answer.calls.is_empty());
    if p == OpenaiCompatible {
        assert_eq!(answer.usage.output, Some(7));
    }
    Ok(())
}

#[test]
fn z63_all_summary_byte_splits_and_eof() {
    let mut misses = 0;
    for p in PROTOCOLS {
        for crlf in [false, true] {
            let (mut total, mut wrong, mut divergent) = (0, 0, 0);
            for c in cases(p, crlf) {
                let bytes = &c.bytes[..];
                let whole = decode(p, std::iter::once(bytes));
                let mut check = |got: Result<()>| {
                    total += 1;
                    wrong += usize::from(got != c.expected);
                    divergent += usize::from(got != whole);
                };
                check(whole);
                check(decode(p, bytes.chunks(1)));
                for n in 0..=bytes.len() {
                    check(decode(p, [&bytes[..n], &[], &bytes[n..]].into_iter()));
                }
            }
            eprintln!(
                "Z63 decode {p:?} crlf_bom={crlf} total={total} wrong={wrong} divergent={divergent}"
            );
            misses += wrong;
        }
    }
    assert_eq!(misses, 0);
}

#[test]
fn z63_malformed_comment_never_hides_a_truncated_scalar() {
    for p in PROTOCOLS {
        let full = cases(p, false).remove(0).bytes;
        for tail in [b": bad\xef\xbb\n".as_slice(), b": bad\xff\r\n", b": bad\r"] {
            let bytes = [full.as_slice(), tail].concat();
            for cut in full.len()..=bytes.len() {
                let (a, b) = bytes.split_at(cut);
                assert_eq!(decode(p, [a, b].into_iter()), Err(Failure::Invalid));
            }
        }
    }
}

#[test]
fn z63_native_review_never_accepts_a_second_message() {
    for crlf in [false, true] {
        for c in cases(Anthropic, crlf) {
            let body = c.bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&c.bytes);
            assert_eq!(
                Decoder::verify_summary(body, TEXT),
                c.expected,
                "{}",
                c.name
            );
        }
    }
}
