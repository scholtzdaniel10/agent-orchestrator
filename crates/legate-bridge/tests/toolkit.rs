//! The legate-tools server: outline, read_symbol, find_symbol and references over real HTTP.

mod common;

use common::{call_err, client, json_body, rpc};
use legate_bridge::start_bridge;
use legate_bridge::toolkit::toolkit_tools;
use reqwest::Client;
use serde_json::{Value, json};

async fn call_text(
    http: &Client,
    bridge: &legate_bridge::Bridge,
    name: &str,
    args: Value,
) -> String {
    let reply = rpc(
        http,
        bridge,
        json!({"id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}),
    )
    .await;
    let body = json_body(&reply);
    assert!(body["result"].get("isError").is_none(), "{body}");
    body["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_toolkit_outlines_reads_and_finds_code_inside_its_folder_only() {
    let dir = std::env::temp_dir().join(format!("legate-toolkit-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("target")).unwrap();
    std::fs::write(
        dir.join("src/shop.rs"),
        "pub struct Shop {\n    open: bool,\n}\n\nimpl Shop {\n    pub fn open(&self) -> bool {\n        self.open\n    }\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.rs"),
        "fn main() {\n    let shop = make();\n    shop.open();\n}\n\nfn make() -> Shop {\n    todo!()\n}\n",
    )
    .unwrap();
    std::fs::write(dir.join("target/junk.rs"), "fn open() {}\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .unwrap();
    assert!(init.success());

    let bridge = start_bridge(toolkit_tools(dir.clone())).await.unwrap();
    let http = client();

    assert_eq!(
        call_text(&http, &bridge, "outline", json!({"path": "src/shop.rs"})).await,
        "src/shop.rs (9 lines)\n1-3 struct Shop\n5-9 impl Shop\n  6-8 fn open"
    );
    assert_eq!(
        call_text(
            &http,
            &bridge,
            "read_symbol",
            json!({"path": "src/shop.rs", "name": "Shop::open"})
        )
        .await,
        "src/shop.rs:6-8\n    pub fn open(&self) -> bool {\n        self.open\n    }"
    );
    assert_eq!(
        call_text(&http, &bridge, "find_symbol", json!({"name": "open"})).await,
        "src/shop.rs:6-8 fn open",
        "an ignored folder is not searched"
    );
    let uses = call_text(&http, &bridge, "references", json!({"name": "open"})).await;
    assert!(uses.contains("src/main.rs:3: shop.open();"), "{uses}");
    assert!(uses.contains("src/shop.rs:2: open: bool,"), "{uses}");
    assert!(!uses.contains("target/"), "{uses}");

    let outside = call_err(&http, &bridge, "outline", json!({"path": "../x.rs"})).await;
    assert!(outside.contains("outside this job's folder"), "{outside}");
    let missing = call_err(
        &http,
        &bridge,
        "read_symbol",
        json!({"path": "src/shop.rs", "name": "close"}),
    )
    .await;
    assert!(missing.contains("It has: Shop, Shop, open"), "{missing}");

    bridge.close().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
