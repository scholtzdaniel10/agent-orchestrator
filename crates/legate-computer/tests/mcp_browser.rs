//! A browser screen end to end, the way a run sees it: MCP over HTTP to the screen's own
//! server, and the live view as an MJPEG stream. Starts a real headless browser, so it is
//! ignored by default: `cargo test -p legate-computer --test mcp_browser -- --ignored`.

use std::time::Duration;

use legate_computer::{Hub, OpenRequest};
use legate_core::{ComputerPrefs, JobAccess, ScreenKind, ScreenMode};
use serde_json::{Value, json};

const PAGE: &str = "data:text/html,<title>Form</title><h1>Sign up</h1><label>Name <input id=n></label><select id=c><option>Red</option><option>Blue</option></select><button onclick=\"document.querySelector('h1').textContent='Hi '+n.value+' '+c.value\">Send</button>";

struct Client {
    http: reqwest::Client,
    url: String,
    token: String,
    next: u64,
}

impl Client {
    async fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let reply: Value = self
            .http
            .post(&self.url)
            .bearer_auth(&self.token)
            .json(&json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(reply.get("error").is_none(), "{method}: {reply}");
        reply["result"].clone()
    }

    async fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self
            .rpc(
                "tools/call",
                json!({ "name": tool, "arguments": arguments }),
            )
            .await;
        assert_ne!(
            result["isError"],
            Value::Bool(true),
            "{tool} {arguments}: {result}"
        );
        result
    }
}

fn text(result: &Value) -> String {
    result["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn ref_of(snapshot: &str, needle: &str) -> String {
    let line = snapshot
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no {needle} in\n{snapshot}"));
    line.split("[ref=")
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap()
        .to_string()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "starts a real browser"]
async fn an_agent_fills_a_form_over_mcp_while_the_person_watches() {
    if legate_computer::browser::find_browser("auto").is_none() {
        eprintln!("no Chrome or Edge here");
        return;
    }
    let dir = std::env::temp_dir().join(format!("legate-mcp-browser-{}", std::process::id()));
    let hub = Hub::new(dir.clone(), ComputerPrefs::default());
    let (info, bridge) = hub
        .open(OpenRequest {
            kind: ScreenKind::Browser,
            mode: Some(ScreenMode::Background),
            url: Some(PAGE.to_string()),
            title: "Sign-up test".to_string(),
            job: Some("job-1".to_string()),
            access: JobAccess::Read,
        })
        .await
        .unwrap();
    assert_eq!(bridge.tools, ["computer", "browser", "screen"]);
    let mut client = Client {
        http: reqwest::Client::new(),
        url: bridge.url.clone(),
        token: bridge.token.clone(),
        next: 0,
    };
    client
        .rpc("initialize", json!({ "protocolVersion": "2025-06-18" }))
        .await;
    let listed = client.rpc("tools/list", json!({})).await;
    assert_eq!(listed["tools"].as_array().unwrap().len(), 3);

    // The person opens the live view.
    let live_url = info.live_url.clone().unwrap();
    let mut live = reqwest::get(&live_url).await.unwrap();
    assert!(
        live.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("multipart/x-mixed-replace")
    );
    let first = tokio::time::timeout(Duration::from_secs(10), live.chunk())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(first.starts_with(b"--legateframe\r\nContent-Type: image/jpeg"));

    // Pixels.
    let shot = client
        .call("computer", json!({ "action": "screenshot" }))
        .await;
    assert_eq!(shot["content"][1]["type"], "image");
    assert_eq!(shot["content"][1]["mimeType"], "image/jpeg");
    assert!(text(&shot).contains("1280x800"), "{}", text(&shot));

    // The page, by refs.
    let snapshot = text(
        &client
            .call("browser", json!({ "action": "snapshot" }))
            .await,
    );
    assert!(snapshot.contains("heading 1 \"Sign up\""), "{snapshot}");
    let name = ref_of(&snapshot, "textbox \"Name\"");
    let colour = ref_of(&snapshot, "combobox");
    let send = ref_of(&snapshot, "button \"Send\"");
    client
        .call(
            "browser",
            json!({ "action": "type", "ref": name, "text": "Ada" }),
        )
        .await;
    client
        .call(
            "browser",
            json!({ "action": "select", "ref": colour, "values": ["Blue"] }),
        )
        .await;
    let after = text(
        &client
            .call("browser", json!({ "action": "click", "ref": send }))
            .await,
    );
    assert!(after.contains("Hi Ada Blue"), "{after}");
    let found = text(
        &client
            .call("browser", json!({ "action": "find", "text": "ada" }))
            .await,
    );
    assert!(found.contains("Hi Ada Blue"), "{found}");

    // Pixel clicks land where the screenshot says: click the heading's text.
    let clicked = client
        .call(
            "computer",
            json!({ "action": "left_click", "coordinate": [40, 40] }),
        )
        .await;
    assert!(
        text(&clicked).starts_with("Clicked at 40, 40"),
        "{}",
        text(&clicked)
    );
    assert_eq!(clicked["content"][1]["type"], "image");

    // The person takes over: the agent's next action waits until they hand it back.
    hub.take_over(&info.id).unwrap();
    let waiting = {
        let mut client = Client {
            http: reqwest::Client::new(),
            url: bridge.url.clone(),
            token: bridge.token.clone(),
            next: 100,
        };
        tokio::spawn(async move {
            client
                .call("computer", json!({ "action": "key", "text": "Tab" }))
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !waiting.is_finished(),
        "the agent must wait while the person drives"
    );
    hub.person_input(
        &info.id,
        legate_core::PersonInput::Text {
            text: "x".to_string(),
        },
    )
    .await
    .unwrap();
    hub.hand_back(&info.id).unwrap();
    let pressed = tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .unwrap()
        .unwrap();
    assert!(
        text(&pressed).starts_with("Pressed Tab"),
        "{}",
        text(&pressed)
    );

    let about = text(&client.call("screen", json!({ "action": "info" })).await);
    assert!(about.contains("Browser (in the background)"), "{about}");
    let listed = hub.list();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].actions >= 4, "{:?}", listed[0]);

    drop(live);
    hub.close_for_job("job-1").await;
    // The panel keeps the closed screen with its last picture until it is dismissed.
    let closed = hub.list();
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].state, legate_core::ScreenState::Closed);
    assert!(closed[0].live_url.is_none());
    let last = reqwest::get(closed[0].shot_url.clone().unwrap())
        .await
        .unwrap();
    assert_eq!(last.headers()["content-type"], "image/jpeg");
    hub.dismiss(&info.id);
    assert!(hub.list().is_empty());
    // The screen's MCP server is gone with it.
    assert!(
        reqwest::Client::new()
            .post(&bridge.url)
            .bearer_auth(&bridge.token)
            .json(&json!({}))
            .send()
            .await
            .is_err()
    );
    hub.close_all().await;
    let _ = std::fs::remove_dir_all(dir);
}
