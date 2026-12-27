use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

#[test]
fn every_tool_is_defined_once_and_only_known_names_are_ours() {
    let rows = definitions();
    let names: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, TOOLS);
    assert!(owns("mcp__llsccaiBrowser__browser_open"));
    assert_eq!(tool(UPLOAD_NAME), Some(UPLOAD));
    for name in [
        "browser_open",
        "mcp__llsccaiBrowser__",
        "mcp__llsccaiBrowser__run",
    ] {
        assert!(!owns(name), "{name}");
    }
    assert!(read_only("browser_screenshot") && !read_only("browser_eval"));
}

#[test]
fn only_web_addresses_can_be_opened() {
    for url in [
        "https://example.com/a?b=c",
        "http://localhost:5173",
        "http://192.168.1.4/",
    ] {
        assert!(address(&json!(url)).is_ok(), "{url}");
    }
    for url in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "example.com",
        "http://169.254.169.254/latest",
        "http://metadata.google.internal/",
        "https://user:secret@example.com",
        "",
    ] {
        assert!(address(&json!(url)).is_err(), "{url}");
    }
    assert!(address(&Value::Null).is_err());
}

#[test]
fn the_main_area_keeps_the_profile_that_both_had() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(old.join("Default")).unwrap();
    std::fs::write(old.join("Local State"), "{}").unwrap();
    std::fs::write(old.join("Default/Cookies"), "signed in").unwrap();
    for _ in 0..2 {
        separate_profiles(tmp.path());
        let kept = std::fs::read_to_string(old.join("main/Default/Cookies")).unwrap();
        assert_eq!(kept, "signed in");
        assert_eq!(std::fs::read_dir(&old).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
    }
}

#[tokio::test]
async fn nothing_starts_without_a_page_or_an_environment() {
    let browsers = Browsers::default();
    let (project, area) = (Uuid::new_v4(), Area::Main);
    let read = browsers
        .call(project, area, "browser_get_content", json!({}), false)
        .await;
    assert!(read.failed && read.text.contains("No page is open"));
    let open = json!({"url":"https://example.com"});
    let open = browsers.call(project, area, OPEN, open, false).await;
    assert!(open.failed && open.text.contains("not ready"));
    let view = Action::View {
        after: None,
        width: 1,
        height: 1,
    };
    assert_eq!(
        browsers.act(project, area, view).await.unwrap()["tabs"],
        json!([])
    );
    let bad: Result<Action, _> = serde_json::from_value(json!({"kind":"content","script":"x"}));
    assert!(bad.is_err() || matches!(bad, Ok(Action::Content)));
}

/// The real host, core and browser with one local page.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "ZONECODE_TEST_SET names an installed set and ZONECODE_TEST_BROWSER the Chromium program; loopback only"]
async fn installed_browser_is_driven_and_shown() {
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    let chromium = PathBuf::from(std::env::var_os("ZONECODE_TEST_BROWSER").unwrap());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (tools, home) = (root.join("tools"), root.join("home"));
    std::fs::create_dir(&tools).unwrap();
    std::fs::create_dir(&home).unwrap();
    std::fs::copy(set.join("node"), tools.join("node")).unwrap();
    let core = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../node_modules/playwright-core")
        .canonicalize()
        .unwrap();
    let site = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", site.local_addr().unwrap());
    thread::spawn(move || {
        for socket in site.incoming() {
            // A browser keeps spare connections open, which must not hold up another one.
            thread::spawn(move || {
                let mut socket = socket.unwrap();
                let _ = socket.read(&mut [0; 4096]);
                let body = "<title>Walks</title><style>*{margin:0}</style><select style='width:200px;height:40px'><option>One<option>Two</select><button onclick=\"document.title='Clicked';this.textContent='Done'\">Go</button><!-- note -->";
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    let cmd = command(&Program::fixture(&tools), &core, &chromium, &home, &root).unwrap();
    let browsers = Browsers::default();
    *locked(&browsers.host) = Some(Arc::new(Connection::start(cmd, Vec::new()).unwrap()));
    let (project, area) = (Uuid::new_v4(), Area::Main);
    let call = async |tool: &str, args: Value| {
        let out = browsers.call(project, area, tool, args, false).await;
        assert!(!out.failed, "{tool}: {}", out.text);
        out
    };
    let out = call(OPEN, json!({"url":url})).await;
    assert!(out.text.contains("Title: Walks"), "{}", out.text);
    let out = call("browser_get_content", json!({})).await;
    let at = out.text.find("button \"Go\" [ref=").unwrap();
    let id = out.text[at + 17..].split(']').next().unwrap().to_owned();
    let out = call("browser_act", json!({"action":"click","ref":id})).await;
    assert!(out.text.contains("Title: Clicked"), "{}", out.text);
    let out = call("browser_get_source", json!({})).await;
    assert!(out.text.contains(">Done</button>"), "{}", out.text);
    let out = call("browser_get_source", json!({"original":true})).await;
    assert!(out.text.contains("<!-- note -->"), "{}", out.text);
    let out = call("browser_screenshot", json!({})).await;
    assert_eq!((out.images.len(), out.images[0].mime), (1, "image/jpeg"));
    let failed = browsers
        .call(
            project,
            area,
            "browser_eval",
            json!({"script":"nope()"}),
            false,
        )
        .await;
    assert!(failed.failed && !failed.text.contains(root.to_str().unwrap()));

    // Another browser knows nothing of the first one.
    let script = json!({"browser":1,"script":"localStorage.name = 'one'"});
    call("browser_eval", script).await;
    let out = call(OPEN, json!({"url":url,"forceNew":true})).await;
    assert!(out.text.contains("Browser: 2 (also open: 1)"));
    let script = json!({"browser":2,"script":"String(localStorage.name)"});
    let out = call("browser_eval", script).await;
    assert!(out.text.contains("undefined"), "{}", out.text);
    call("browser_act", json!({"browser":2,"action":"close"})).await;

    // The panel works with the same page.
    let act = async |value: Value| {
        let action = serde_json::from_value(value).unwrap();
        browsers.act(project, area, action).await.unwrap()
    };
    let mut frame = Value::Null;
    let mut view = Value::Null;
    for _ in 0..10 {
        view = act(json!({"kind":"view","after":view["seq"],"width":600,"height":400})).await;
        if !view["frame"].is_null() {
            frame = view["frame"].clone();
        }
    }
    assert!(frame.as_str().unwrap().starts_with("/9j/"));
    assert_eq!(view["tabs"][0]["title"], "Clicked");
    let (tab, shown) = (view["current"].clone(), view["page"].clone());
    let down = json!({"kind":"down","x":20.0,"y":20.0,"at":1.0,"button":"left","count":1});
    act(json!({"kind":"input","tab":shown,"events":[down]})).await;
    let view = act(json!({"kind":"view","after":null,"width":600,"height":400})).await;
    assert_eq!(view["menu"]["options"][1]["label"], "Two", "{view}");
    act(json!({"kind":"choose","index":1})).await;
    let out = call(
        "browser_eval",
        json!({"script":"document.querySelector('select').value"}),
    )
    .await;
    assert!(out.text.contains("Two"), "{}", out.text);
    act(json!({"kind":"close","tab":tab})).await;
    let view = act(json!({"kind":"view","after":null,"width":600,"height":400})).await;
    assert_eq!(view["tabs"], json!([]));
    browsers.shutdown();
    assert!(browsers.running().is_none());
}
