//! A Linear MCP server on the loopback. It answers `RetrieveEntities` with one
//! issue, counts the requests it gets and can be told to fail.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use camino::Utf8Path;
use serde_json::{Value, json};

#[derive(Default)]
struct State {
    /// The result of `tools/call`.
    answer: Value,
    /// The HTTP status every request gets instead of an answer.
    failure: Option<u16>,
    /// The JSON-RPC error `tools/call` gets instead of a result.
    refusal: Option<i64>,
    /// What happens elsewhere while Linear answers.
    meanwhile: Option<Box<dyn Fn() + Send>>,
    requests: Vec<Value>,
}

pub(crate) struct FakeLinear {
    url: String,
    state: Arc<Mutex<State>>,
}

impl FakeLinear {
    /// Serve `issue` until the test ends.
    pub(crate) fn start(issue: &Value) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                serve(&mut stream.unwrap(), &shared);
            }
        });
        let linear = Self { url, state };
        linear.set(issue);
        linear
    }

    /// Declare this server as `linear` in the hall's `ivar.json`.
    pub(crate) fn declare(&self, root: &Utf8Path) {
        let path = root.join("ivar.json");
        let mut manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        manifest["mcp"] = json!([{ "name": "linear", "type": "http", "url": self.url }]);
        std::fs::write(&path, manifest.to_string()).unwrap();
    }

    /// Linear now has `issue`.
    pub(crate) fn set(&self, issue: &Value) {
        self.answer(json!({ "structuredContent": { "entities": [issue] } }));
    }

    /// The whole result of the next calls, for an answer that is not an issue.
    pub(crate) fn answer(&self, result: Value) {
        self.state.lock().unwrap().answer = result;
    }

    /// Fail every request with `status`; `None` answers again.
    pub(crate) fn fail(&self, status: Option<u16>) {
        self.state.lock().unwrap().failure = status;
    }

    /// Refuse the tool call with the JSON-RPC error `code`.
    pub(crate) fn refuse(&self, code: i64) {
        self.state.lock().unwrap().refusal = Some(code);
    }

    /// Do `what` while each request waits for its answer.
    pub(crate) fn meanwhile(&self, what: impl Fn() + Send + 'static) {
        self.state.lock().unwrap().meanwhile = Some(Box::new(what));
    }

    /// Every message received, in order.
    pub(crate) fn requests(&self) -> Vec<Value> {
        self.state.lock().unwrap().requests.clone()
    }
}

/// An issue as Linear answers it, with no documents and no sub-issues.
pub(crate) fn issue(id: &str, title: &str, description: &str) -> Value {
    let mut issue = task(id, title, description);
    issue["documents"] = json!([]);
    issue["subIssues"] = json!({ "page": { "hasMore": false }, "items": [] });
    issue
}

/// A sub-issue as Linear answers it.
pub(crate) fn task(id: &str, title: &str, description: &str) -> Value {
    json!({
        "identifier": id, "title": title, "description": description,
        "url": format!("https://linear.app/acme/issue/{id}/some-title"),
        "status": "Backlog", "statusType": "backlog",
        "trashed": false, "delegate": null, "relations": []
    })
}

fn serve(stream: &mut TcpStream, state: &Mutex<State>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 {
            return;
        }
        let line = line.trim().to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let request: Value = serde_json::from_slice(&body).unwrap();

    let mut state = state.lock().unwrap();
    if let Some(meanwhile) = &state.meanwhile {
        meanwhile();
    }
    let mut reply = json!({ "jsonrpc": "2.0", "id": request["id"] });
    match (request["method"].as_str(), state.refusal) {
        (Some("initialize"), _) => reply["result"] = json!({ "protocolVersion": "2025-03-26" }),
        (_, Some(code)) => reply["error"] = json!({ "code": code, "message": "refused" }),
        _ => reply["result"] = state.answer.clone(),
    }
    let reply = reply.to_string();
    let status = state.failure.unwrap_or(200);
    state.requests.push(request);
    drop(state);
    write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    )
    .unwrap();
}
