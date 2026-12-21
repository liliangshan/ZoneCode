//! Verified model identity narrows the request, not the call within it.
use super::*;
use crate::providers::Call;

fn grant(id: &str, name: &str, arguments: &Value) -> Call {
    Call {
        id: id.into(),
        name: name.into(),
        arguments: arguments.clone(),
    }
}

fn same_turn(remove: bool) {
    let (_tmp, store, [p, _], _) = setup();
    for tool in [GENERATE, EDIT] {
        let mut s = stream::Stream::new((p.project_id, Area::Main), 1, Uuid::new_v4());
        s.full_access = true;
        let name = format!("{PREFIX}{tool}");
        let input = json!({"prompt":"fixture","size":"512x512"});
        bind(
            &mut s,
            &store,
            vec![grant("a", &name, &input), grant("b", &name, &input)],
            true,
        );
        if remove {
            assert!(s.image_grants.remove("a").is_some());
        } else {
            assert!(s.consume_image_call(&name, &input, Some("a")));
        }
        assert!(!s.consume_image_call(&name, &input, None));
        let late = s.consume_scoped_image(&name, &input, None, false, true);
        let exact = s.consume_image_call(&name, &input, Some("b"));
        println!("z17 removed={remove} model_only={late} exact_b={exact}");
        assert_eq!((late, exact), (false, true));
        assert!(!s.consume_scoped_image(&name, &input, Some("b"), true, true));
    }
}

#[test]
fn z17_same_turn_denied() {
    same_turn(true);
}

#[test]
fn z17_same_turn_duplicate() {
    same_turn(false);
}

#[test]
fn z17_unique_legacy_and_current_model() {
    let (_tmp, store, [p, _], _) = setup();
    let mut s = stream::Stream::new((p.project_id, Area::Main), 1, Uuid::new_v4());
    s.full_access = true;
    let name = format!("{PREFIX}{GENERATE}");
    let one = json!({"prompt":"fixture"});
    let two = json!({"prompt":"different"});
    bind(
        &mut s,
        &store,
        vec![grant("a", &name, &one), grant("b", &name, &two)],
        true,
    );
    assert!(s.consume_image_call(&name, &one, None));
    assert!(s.consume_image_call(&name, &two, None));
    bind(&mut s, &store, vec![grant("next", &name, &one)], true);
    assert!(!s.consume_image_call(&name, &one, None));
    assert!(s.consume_scoped_image(&name, &one, None, false, true));
    assert!(!s.consume_scoped_image(&name, &one, None, true, true));
}

#[test]
fn z17_history_limit_does_not_restore_legacy_grants() {
    let (_tmp, store, [p, _], _) = setup();
    let mut s = stream::Stream::new((p.project_id, Area::Main), 1, Uuid::new_v4());
    s.full_access = true;
    let name = format!("{PREFIX}{GENERATE}");
    for batch in 0..33 {
        let calls = (0..64)
            .map(|n| grant(&format!("{batch}-{n}"), &name, &json!({"n":batch*64+n})))
            .collect();
        bind(&mut s, &store, calls, true);
    }
    let input = json!({"n":0});
    bind(&mut s, &store, vec![grant("after", &name, &input)], true);
    assert!(!s.consume_image_call(&name, &input, None));
    assert!(!s.consume_scoped_image(&name, &input, None, true, false));
    assert!(s.consume_scoped_image(&name, &input, Some("after"), true, true));
}
