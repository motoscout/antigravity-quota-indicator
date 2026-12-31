use std::fs::OpenOptions;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::mpsc;

mod grpc_client;
mod json;
mod quota;

use grpc_client::QuotaGrpcClient;
use json::{parse_json, JsonValue};
use quota::QuotaSnapshot;

const APP_URI: &str = "ui://antigravity-quota-indicator/app.html";
const MIME_TYPE: &str = "text/html;profile=mcp-app";
const APP_HTML: &str = include_str!("app.html");
const DEFAULT_POLL_INTERVAL_SECS: u64 = 15;
const LOG_PATH: &str = "/tmp/antigravity_quota_indicator.log";

fn log_event(msg: &str) {
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(LOG_PATH) {
        let _ = writeln!(f, "[{}] {}", ts_ms, msg);
    }
}

struct Config {
    ls_address: String,
    csrf_token: String,
    poll_interval_secs: u64,
    mock: bool,
}

impl Config {
    fn from_env_and_args() -> Self {
        let mut ls_address = std::env::var("ANTIGRAVITY_LS_ADDRESS").unwrap_or_default();
        let mut csrf_token = std::env::var("ANTIGRAVITY_CSRF_TOKEN").unwrap_or_default();
        let mut poll_interval_secs = std::env::var("QUOTA_POLL_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(DEFAULT_POLL_INTERVAL_SECS);
        let mut mock = false;

        let args: Vec<String> = std::env::args().collect();
        let mut i = 1;
        while i < args.len() {
            match args[i].as_str() {
                "--ls-address" if i + 1 < args.len() => {
                    ls_address = args[i + 1].clone();
                    i += 2;
                }
                "--csrf" if i + 1 < args.len() => {
                    csrf_token = args[i + 1].clone();
                    i += 2;
                }
                "--interval" if i + 1 < args.len() => {
                    if let Ok(v) = args[i + 1].parse::<u64>() {
                        if v > 0 {
                            poll_interval_secs = v;
                        }
                    }
                    i += 2;
                }
                "--mock" => {
                    mock = true;
                    i += 1;
                }
                _ => {
                    i += 1;
                }
            }
        }

        Self {
            ls_address,
            csrf_token,
            poll_interval_secs,
            mock,
        }
    }
}

struct ServerState {
    snapshot: QuotaSnapshot,
    initialized: bool,
    last_emitted_title: String,
    list_changed_count: u64,
    mock_index: usize,
    last_conn_status: Option<(bool, Option<String>)>,
}

struct AppContext {
    config: Config,
    state: Mutex<ServerState>,
    stdout_lock: Mutex<()>,
    grpc_client: tokio::sync::Mutex<Option<QuotaGrpcClient>>,
}

impl AppContext {
    fn write_json(&self, val: &JsonValue) {
        let line = val.to_json_string();
        let _guard = self.stdout_lock.lock().unwrap_or_else(|e| e.into_inner());
        let stdout = std::io::stdout();
        let mut handle = stdout.lock();
        let _ = writeln!(handle, "{}", line);
        let _ = handle.flush();
    }

    fn apply_snapshot(&self, snap: QuotaSnapshot) -> (QuotaSnapshot, u64) {
        let (should_emit, count, emitted_title, status_change) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let new_title = snap.title.clone();
            let status = (snap.connected, snap.error.clone());
            let status_change = if st.last_conn_status.as_ref() != Some(&status) {
                st.last_conn_status = Some(status.clone());
                Some(status)
            } else {
                None
            };
            st.snapshot = snap.clone();
            if st.initialized && new_title != st.last_emitted_title {
                st.last_emitted_title = new_title.clone();
                st.list_changed_count += 1;
                (true, st.list_changed_count, new_title, status_change)
            } else {
                (false, st.list_changed_count, new_title, status_change)
            }
        };

        if let Some((connected, err)) = status_change {
            if connected {
                log_event(&format!("POLL connected title={}", emitted_title));
            } else {
                log_event(&format!(
                    "POLL disconnected error={}",
                    err.as_deref().unwrap_or("unknown")
                ));
            }
        }

        if should_emit {
            log_event(&format!(
                "OUT notifications/tools/list_changed count={} title={}",
                count, emitted_title
            ));
            let notif = JsonValue::obj(vec![
                ("jsonrpc", JsonValue::s("2.0")),
                ("method", JsonValue::s("notifications/tools/list_changed")),
            ]);
            self.write_json(&notif);
        }

        (snap, count)
    }

    fn current_snapshot_and_count(&self) -> (QuotaSnapshot, u64) {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (st.snapshot.clone(), st.list_changed_count)
    }

    async fn poll_once(&self, advance_mock: bool) -> (QuotaSnapshot, u64) {
        if self.config.mock {
            let next_idx = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if advance_mock {
                    st.mock_index = (st.mock_index + 1) % 4;
                }
                st.mock_index
            };
            let snap = QuotaSnapshot::mock_state(next_idx);
            return self.apply_snapshot(snap);
        }

        if self.config.ls_address.is_empty() || self.config.csrf_token.is_empty() {
            let snap = QuotaSnapshot::disconnected(
                "Missing ANTIGRAVITY_LS_ADDRESS or ANTIGRAVITY_CSRF_TOKEN.",
            );
            return self.apply_snapshot(snap);
        }

        let mut client_guard = self.grpc_client.lock().await;
        if client_guard.is_none() {
            match QuotaGrpcClient::connect(&self.config.ls_address, self.config.csrf_token.clone())
                .await
            {
                Ok(client) => {
                    *client_guard = Some(client);
                }
                Err(e) => {
                    let snap = QuotaSnapshot::disconnected(format!(
                        "Failed to connect to language server: {}",
                        e
                    ));
                    return self.apply_snapshot(snap);
                }
            }
        }

        let res = match client_guard.as_mut() {
            Some(client) => client.retrieve_quota_summary().await,
            None => unreachable!(),
        };

        match res {
            Ok(resp) => {
                drop(client_guard);
                self.apply_snapshot(QuotaSnapshot::from_grpc(&resp))
            }
            Err(e) => {
                *client_guard = None;
                drop(client_guard);
                let snap = QuotaSnapshot::disconnected(format!("Quota RPC failed: {}", e));
                self.apply_snapshot(snap)
            }
        }
    }
}

fn build_tools_list(title: &str) -> JsonValue {
    let entrypoints = JsonValue::Array(vec![
        JsonValue::obj(vec![
            ("type", JsonValue::s("global")),
            ("title", JsonValue::s(title)),
        ]),
        JsonValue::obj(vec![
            ("type", JsonValue::s("aux_pane")),
            ("title", JsonValue::s(title)),
        ]),
    ]);

    let open_tool = JsonValue::obj(vec![
        ("name", JsonValue::s("open_quota_indicator")),
        ("title", JsonValue::s(title)),
        (
            "description",
            JsonValue::s("Open the Antigravity Quota Indicator detail view."),
        ),
        (
            "inputSchema",
            JsonValue::obj(vec![
                ("type", JsonValue::s("object")),
                ("properties", JsonValue::obj(vec![])),
            ]),
        ),
        (
            "_meta",
            JsonValue::obj(vec![
                (
                    "ui",
                    JsonValue::obj(vec![("resourceUri", JsonValue::s(APP_URI))]),
                ),
                (
                    "com.google.antigravity/ui",
                    JsonValue::obj(vec![("entrypoints", entrypoints)]),
                ),
            ]),
        ),
    ]);

    let refresh_tool = JsonValue::obj(vec![
        ("name", JsonValue::s("refresh_quota")),
        ("title", JsonValue::s("Refresh Quota")),
        (
            "description",
            JsonValue::s("Force an immediate quota poll and update the indicator."),
        ),
        (
            "inputSchema",
            JsonValue::obj(vec![
                ("type", JsonValue::s("object")),
                ("properties", JsonValue::obj(vec![])),
            ]),
        ),
        (
            "_meta",
            JsonValue::obj(vec![(
                "ui",
                JsonValue::obj(vec![(
                    "visibility",
                    JsonValue::Array(vec![JsonValue::s("app")]),
                )]),
            )]),
        ),
    ]);

    JsonValue::obj(vec![("tools", JsonValue::Array(vec![open_tool, refresh_tool]))])
}

fn build_tool_result(snap: &QuotaSnapshot, list_changed_count: u64, poll_interval_secs: u64) -> JsonValue {
    JsonValue::obj(vec![
        (
            "content",
            JsonValue::Array(vec![JsonValue::obj(vec![
                ("type", JsonValue::s("text")),
                ("text", JsonValue::s(snap.summary_text())),
            ])]),
        ),
        (
            "structuredContent",
            snap.to_json(list_changed_count, poll_interval_secs),
        ),
    ])
}

fn send_response(ctx: &AppContext, id: JsonValue, result: JsonValue) {
    let resp = JsonValue::obj(vec![
        ("jsonrpc", JsonValue::s("2.0")),
        ("id", id),
        ("result", result),
    ]);
    ctx.write_json(&resp);
}

fn send_error(ctx: &AppContext, id: JsonValue, code: i64, message: impl Into<String>) {
    let resp = JsonValue::obj(vec![
        ("jsonrpc", JsonValue::s("2.0")),
        ("id", id),
        (
            "error",
            JsonValue::obj(vec![
                ("code", JsonValue::Int(code)),
                ("message", JsonValue::s(message)),
            ]),
        ),
    ]);
    ctx.write_json(&resp);
}

async fn handle_message(ctx: &Arc<AppContext>, msg: JsonValue) {
    let Some(method) = msg.get("method").and_then(|v| v.as_str()) else {
        return;
    };
    let Some(id) = msg.get("id").cloned() else {
        // Notification (no id); nothing to reply to.
        return;
    };
    let params = msg.get("params");

    match method {
        "initialize" => {
            let proto_version = params
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str())
                .unwrap_or("2025-03-26");

            let result = JsonValue::obj(vec![
                ("protocolVersion", JsonValue::s(proto_version)),
                (
                    "capabilities",
                    JsonValue::obj(vec![
                        (
                            "tools",
                            JsonValue::obj(vec![("listChanged", JsonValue::Bool(true))]),
                        ),
                        ("resources", JsonValue::obj(vec![])),
                    ]),
                ),
                (
                    "serverInfo",
                    JsonValue::obj(vec![
                        ("name", JsonValue::s("antigravity-quota-indicator")),
                        ("version", JsonValue::s("0.1.0")),
                    ]),
                ),
            ]);

            send_response(ctx, id, result);
            log_event(&format!("IN  initialize protocolVersion={}", proto_version));

            {
                let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                st.initialized = true;
                st.last_emitted_title = st.snapshot.title.clone();
            }
        }
        "ping" => {
            send_response(ctx, id, JsonValue::obj(vec![]));
        }
        "tools/list" => {
            let title = {
                let st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                st.snapshot.title.clone()
            };
            log_event(&format!("IN  tools/list title={}", title));
            send_response(ctx, id, build_tools_list(&title));
        }
        "tools/call" => {
            let name = params
                .and_then(|p| p.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match name {
                "open_quota_indicator" => {
                    let (snap, count) = ctx.current_snapshot_and_count();
                    let interval = ctx.config.poll_interval_secs;
                    send_response(ctx, id, build_tool_result(&snap, count, interval));
                }
                "refresh_quota" => {
                    let (snap, count) = ctx.poll_once(true).await;
                    let interval = ctx.config.poll_interval_secs;
                    send_response(ctx, id, build_tool_result(&snap, count, interval));
                }
                other => {
                    send_error(ctx, id, -32602, format!("Unknown tool: {}", other));
                }
            }
        }
        "resources/list" => {
            let res = JsonValue::obj(vec![(
                "resources",
                JsonValue::Array(vec![JsonValue::obj(vec![
                    ("uri", JsonValue::s(APP_URI)),
                    ("name", JsonValue::s("Antigravity Quota Indicator UI")),
                    ("mimeType", JsonValue::s(MIME_TYPE)),
                    (
                        "_meta",
                        JsonValue::obj(vec![(
                            "ui",
                            JsonValue::obj(vec![("prefersBorder", JsonValue::Bool(false))]),
                        )]),
                    ),
                ])]),
            )]);
            send_response(ctx, id, res);
        }
        "resources/read" => {
            let uri = params
                .and_then(|p| p.get("uri"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if uri == APP_URI {
                let res = JsonValue::obj(vec![(
                    "contents",
                    JsonValue::Array(vec![JsonValue::obj(vec![
                        ("uri", JsonValue::s(APP_URI)),
                        ("mimeType", JsonValue::s(MIME_TYPE)),
                        ("text", JsonValue::s(APP_HTML)),
                        (
                            "_meta",
                            JsonValue::obj(vec![(
                                "ui",
                                JsonValue::obj(vec![("prefersBorder", JsonValue::Bool(false))]),
                            )]),
                        ),
                    ])]),
                )]);
                send_response(ctx, id, res);
            } else {
                send_error(ctx, id, -32002, format!("Resource not found: {}", uri));
            }
        }
        other => {
            send_error(ctx, id, -32601, format!("Method not found: {}", other));
        }
    }
}

#[tokio::main]
async fn main() {
    let config = Config::from_env_and_args();
    log_event(&format!(
        "START mode={} poll_interval_secs={} ls_addr_set={} csrf_set={}",
        if config.mock { "mock" } else { "live" },
        config.poll_interval_secs,
        !config.ls_address.is_empty(),
        !config.csrf_token.is_empty(),
    ));
    let initial_snapshot = if config.mock {
        QuotaSnapshot::mock_state(0)
    } else {
        QuotaSnapshot::disconnected("Waiting for initial quota poll...")
    };
    let poll_interval = Duration::from_secs(config.poll_interval_secs);

    let ctx = Arc::new(AppContext {
        config,
        state: Mutex::new(ServerState {
            last_emitted_title: initial_snapshot.title.clone(),
            snapshot: initial_snapshot,
            initialized: false,
            list_changed_count: 0,
            mock_index: 0,
            last_conn_status: None,
        }),
        stdout_lock: Mutex::new(()),
        grpc_client: tokio::sync::Mutex::new(None),
    });

    // Background live poller (only polls automatically in live mode).
    let poll_ctx = Arc::clone(&ctx);
    tokio::spawn(async move {
        if poll_ctx.config.mock {
            return;
        }
        loop {
            let _ = poll_ctx.poll_once(false).await;
            tokio::time::sleep(poll_interval).await;
        }
    });

    // Dedicated stdin reader thread (tokio io-std feature is not enabled in Cargo.toml).
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(l) => {
                    if !l.trim().is_empty() && tx.send(l).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    while let Some(line) = rx.recv().await {
        match parse_json(&line) {
            Ok(msg) => {
                handle_message(&ctx, msg).await;
            }
            Err(e) => {
                eprintln!("antigravity-quota-indicator: invalid JSON input: {}", e);
            }
        }
    }
}
