//! P01/P11: two disposable projects, the same URL and credential ID in both areas.
use super::*;

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET; four private CLI areas and a loopback service"]
async fn installed_project_credential_isolation() {
    let (tmp, store, [a, b], _) = setup();
    let tools = tools(tmp.path());
    let service = listener();
    let prefix = format!("http://{}/api/", service.local_addr().unwrap());
    let url = format!("{prefix}orders");
    assert_eq!(store.unlock_vault(false), "ready");
    let values = [Uuid::new_v4().to_string(), Uuid::new_v4().to_string()];
    for (project, value) in [a.project_id, b.project_id].into_iter().zip(&values) {
        for area in [Area::Main, Area::Parallel] {
            store
                .change_policy(
                    project,
                    area,
                    PolicyChange::PermissionMode(Permission::BypassPermissions),
                )
                .unwrap();
        }
        store
            .edit_credentials(project, Uuid::nil(), |rows| {
                rows.create(
                    Uuid::nil(),
                    fields(&prefix),
                    Input::Text(value.clone().into()),
                )
            })
            .unwrap();
    }
    let model = toolbar::local(&store);
    let scan = values.clone();
    let responses = thread::spawn(move || {
        for step in 0..7 {
            let (socket, body) = read_request(&model);
            assert!(scan.iter().all(|v| !body.to_string().contains(v)));
            if step == 6 {
                upstream(socket, step * 2, None, "ordinary chat still works");
                break;
            }
            upstream(
                socket,
                step * 2,
                Some((NAME, json!({"url":url,"credential":"user-chosen"}))),
                "",
            );
            let (socket, body) = read_request(&model);
            assert!(scan.iter().all(|v| !body.to_string().contains(v)));
            let view = result(&body, step * 2);
            if step == 4 {
                assert!(
                    view.contains("notSent")
                        && view.contains("damaged")
                        && !view.contains("orders")
                );
            } else {
                assert!(view.contains("orders"));
            }
            upstream(socket, step * 2 + 1, None, "verified");
        }
    });
    let startup = store.recover_open().unwrap();
    let r = controlled(logged, 20);
    r.configure(Some(environment::Program::fixture(&tools)));
    r.open(&store, &startup, a.project_id);
    r.open(&store, &startup, b.project_id);
    let damaged = tmp
        .path()
        .join("data/project-credentials")
        .join(format!("{}.enc", a.project_id));
    let mut requests = [0; 2];
    for (step, (index, area)) in [
        (0, Area::Main),
        (0, Area::Parallel),
        (1, Area::Main),
        (1, Area::Parallel),
        (0, Area::Parallel),
        (1, Area::Main),
        (0, Area::Main),
    ]
    .into_iter()
    .enumerate()
    {
        let project = [a.project_id, b.project_id][index];
        let key = (project, area);
        if step == 4 {
            // Only the disposable project A ciphertext is damaged. Never reset it implicitly.
            assert!(fs::metadata(&damaged).unwrap().len() > 32);
            fs::write(&damaged, b"incomplete fixture").unwrap();
        }
        let target = fifo::target(&r, &store, key);
        let text = if step == 6 {
            "ordinary local chat"
        } else {
            "verify the authorized local service"
        };
        let owner = r
            .submit_text(&store, fifo::input(&store, target, text))
            .unwrap()
            .execution
            .unwrap();
        if step != 4 && step != 6 {
            let mut socket = accept(&service);
            let wire = read_wire(&socket);
            assert!(wire.starts_with("GET /api/orders "));
            assert!(
                wire.lines()
                    .filter_map(|line| line.strip_prefix("authorization: "))
                    .collect::<Vec<_>>()
                    == [values[index].as_str()]
            );
            requests[index] += 1;
            socket.write_all(&success()).unwrap();
        }
        let packets = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert!(matches!(
            packets.last().unwrap().event,
            Output::Terminal {
                outcome: TurnOutcome::Succeeded
            }
        ));
        if step == 6 {
            assert!(packets.iter().any(|p|matches!(&p.event,Output::Text{delta,..} if delta.contains("ordinary chat still works"))));
        }
        assert!(service.accept().is_err());
        wait(&r, key, Status::Idle);
    }
    responses.join().unwrap();
    assert_eq!(requests, [2, 3]);
    assert!(r.shutdown());
    assert_eq!(fs::read(damaged).unwrap(), b"incomplete fixture");
    assert!(store.credential_list(b.project_id).is_ok());
    let mut counts = [0; 4];
    for root in [&tmp.path().join("data"), &a.path, &b.path] {
        inspect(root, &values, &mut counts);
    }
    assert!(counts[1] >= 4 && counts[2] >= 2 && counts[3] >= 4);
    println!(
        "P01/P11: 2 projects x 2 areas, identical ID and target; HTTP counts={requests:?}, damaged=0 sends, ordinary chat=1, files/journals/archives/logs={counts:?}, hits=0"
    );
}
