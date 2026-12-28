//! A small MCP server used by the integration tests. Not shipped.
//!
//! Behaviour switches (environment):
//! - `MOCK_PROTOCOL`: protocol version to answer with.
//! - `MOCK_SILENT`: never answer and ignore the end of the input. The value
//!   names a file that gets the process id of a child doing the same.
//! - `MOCK_EXIT_ON_START`: exit immediately with an error on stderr.

use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

fn send(out: &Arc<Mutex<std::io::Stdout>>, v: &Value) {
    let mut o = out.lock().unwrap();
    writeln!(o, "{v}").unwrap();
    o.flush().unwrap();
}

fn tool(name: &str, desc: &str) -> Value {
    json!({"name": name, "description": desc, "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": true}})
}

fn main() {
    if std::env::var_os("MOCK_EXIT_ON_START").is_some() {
        eprintln!("mock: error: configuration missing");
        // What a careless server prints: a stored value right where the
        // message is cut, and the proxy with its password.
        let token = std::env::var("MOCK_TOKEN").unwrap_or_default();
        eprintln!("mock: error: {} {token}", "x".repeat(120));
        eprintln!("mock: error: proxy http://me:proxypass@proxy:3128");
        eprintln!("mock: see /tmp/mock.log");
        std::process::exit(2);
    }
    if let Some(file) = std::env::var_os("MOCK_SILENT") {
        if file != "child" {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .env("MOCK_SILENT", "child")
                .spawn()
                .unwrap();
            std::fs::write(file, child.id().to_string()).unwrap();
            child.wait().unwrap();
        }
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let out = Arc::new(Mutex::new(std::io::stdout()));
    eprintln!("mock: started");
    // Noise on stdout must be tolerated by the client.
    {
        let mut o = out.lock().unwrap();
        writeln!(o, "not json, just a log line").unwrap();
        o.flush().unwrap();
    }
    let extra = Arc::new(Mutex::new(false));
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = msg.get("id").cloned();
        let method = msg["method"].as_str().unwrap_or_default().to_owned();
        let Some(id) = id else {
            if method == "notifications/cancelled" {
                eprintln!("mock: cancelled {}", msg["params"]["requestId"]);
            }
            continue;
        };
        if method.is_empty() {
            continue; // a response to our own request
        }
        let reply = |result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
        match method.as_str() {
            "initialize" => {
                let version = std::env::var("MOCK_PROTOCOL").unwrap_or_else(|_| {
                    msg["params"]["protocolVersion"]
                        .as_str()
                        .unwrap_or("2025-06-18")
                        .to_owned()
                });
                send(
                    &out,
                    &reply(json!({
                        "protocolVersion": version,
                        "capabilities": {"tools": {"listChanged": true}},
                        "serverInfo": {"name": "mock-mcp", "version": "1.2.3"}
                    })),
                );
            }
            "ping" => send(&out, &reply(json!({}))),
            "tools/list" => {
                let page2 = msg["params"]["cursor"].as_str() == Some("p2");
                let mut tools = if page2 {
                    vec![
                        tool("env", "Return an environment variable"),
                        tool("slow", "Sleep"),
                        tool("crash", "Exit"),
                    ]
                } else {
                    vec![
                        tool("echo", "Echo text"),
                        tool("fail", "Tool error"),
                        tool("big", "Large output"),
                        tool("add_tool", "Add a tool"),
                        tool("ask_client", "Send a request to the client"),
                        json!({"name": "bad name!", "description": "invalid"}),
                    ]
                };
                if page2 && *extra.lock().unwrap() {
                    tools.push(tool("extra", "Added later"));
                }
                let mut result = json!({"tools": tools});
                if !page2 {
                    result["nextCursor"] = json!("p2");
                }
                send(&out, &reply(result));
            }
            "tools/call" => {
                let name = msg["params"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let args = msg["params"]["arguments"].clone();
                match name.as_str() {
                    "echo" => send(
                        &out,
                        &reply(json!({
                            "content": [{"type": "text", "text": args["text"]}, {"type": "image", "mimeType": "image/png", "data": "AAAA"}],
                            "structuredContent": {"echo": args["text"]}
                        })),
                    ),
                    "fail" => send(
                        &out,
                        &reply(
                            json!({"content": [{"type": "text", "text": "it failed"}], "isError": true}),
                        ),
                    ),
                    "big" => send(
                        &out,
                        &reply(json!({"content": [{"type": "text", "text": "x".repeat(400_000)}]})),
                    ),
                    "env" => {
                        let var = args["name"].as_str().unwrap_or_default();
                        let value = if var == "$CWD" {
                            std::env::current_dir()
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        } else {
                            std::env::var(var).unwrap_or_else(|_| "<unset>".into())
                        };
                        send(
                            &out,
                            &reply(json!({"content": [{"type": "text", "text": value}]})),
                        );
                    }
                    "slow" => {
                        let out = out.clone();
                        let ms = args["ms"].as_u64().unwrap_or(5000);
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(ms));
                            send(
                                &out,
                                &json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": "done"}]}}),
                            );
                        });
                    }
                    "crash" => std::process::exit(3),
                    "add_tool" => {
                        *extra.lock().unwrap() = true;
                        send(
                            &out,
                            &json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}),
                        );
                        send(
                            &out,
                            &reply(json!({"content": [{"type": "text", "text": "added"}]})),
                        );
                    }
                    "ask_client" => {
                        send(
                            &out,
                            &json!({"jsonrpc": "2.0", "id": "srv-1", "method": "sampling/createMessage", "params": {}}),
                        );
                        send(
                            &out,
                            &json!({"jsonrpc": "2.0", "id": "srv-2", "method": "ping"}),
                        );
                        send(
                            &out,
                            &reply(json!({"content": [{"type": "text", "text": "asked"}]})),
                        );
                    }
                    _ => send(
                        &out,
                        &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "unknown tool"}}),
                    ),
                }
            }
            _ => send(
                &out,
                &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}}),
            ),
        }
    }
}
