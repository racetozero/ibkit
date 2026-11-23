//! In-process fake servers for the tests: a fake TWS that answers by
//! scripted rules, and a fake IB FIX acceptor that the test drives.

use crate::{from_json, kind_error};
use ibkit::ErrorKind;
use ibkit_fix::{FixEvent, FixHandle, MemoryStore, Message, SessionConfig};
use napi::Result;
use napi_derive::napi;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;

/// One scripted answer of the fake TWS server: when a request's first field
/// is `msgId` and each `[index, value]` of `when` holds (a negative index
/// counts from the end), the server sends `reply`; with `once`, only for the
/// first such request. In reply fields `{n}` is request field `n`.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct FakeRule {
    msg_id: String,
    #[serde(default)]
    when: Vec<(i64, String)>,
    #[serde(default)]
    once: bool,
    reply: Vec<Vec<String>>,
    #[serde(skip)]
    used: AtomicBool,
}

impl FakeRule {
    fn matches(&self, req: &[String]) -> bool {
        let at = |i: i64| {
            let i = if i < 0 { req.len() as i64 + i } else { i };
            usize::try_from(i).ok().and_then(|i| req.get(i))
        };
        req.first() == Some(&self.msg_id)
            && self.when.iter().all(|(i, v)| at(*i) == Some(v))
            && !(self.once && self.used.swap(true, Ordering::SeqCst))
    }
}

/// `template` with each `{n}` replaced by request field `n`; a `{...}`
/// that is not a field index stays as it is.
fn fill(template: &str, req: &[String]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let field = after.find('}').and_then(|close| {
            let value = req.get(after[..close].parse::<usize>().ok()?)?;
            Some((close, value))
        });
        match field {
            Some((close, value)) => {
                out.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FakeArgs {
    server_version: i32,
    next_valid_id: i32,
    accounts: String,
    rules: Vec<FakeRule>,
    /// Answer the protobuf startup and config requests of server version
    /// 219 and newer instead (the rules are not used).
    protobuf_config: bool,
}

impl Default for FakeArgs {
    fn default() -> Self {
        Self {
            server_version: 178,
            next_valid_id: 1,
            accounts: "DU123456".into(),
            rules: Vec::new(),
            protobuf_config: false,
        }
    }
}

/// The answers of `crates/ibkit/tests/client_account.rs` to the protobuf
/// requests: the startup loads, a config with a message and API settings,
/// and an update that changes `readOnlyApi` when it sets it to false.
fn config_answer(req: &[String]) -> Vec<Vec<String>> {
    use ibkit::tws::pb::PbMsg;
    use ibkit::tws::proto::*;
    use ibkit::tws::testing::{protobuf, unhex};
    if req.get(1).map(String::as_str) != Some("protobuf") {
        return vec![];
    }
    let body = unhex(&req[2]);
    let Ok(m) = PbMsg::parse(&body) else {
        return vec![];
    };
    match req[0].as_str() {
        "5" => vec![protobuf(53, |_| {})],
        "7" => {
            let r = m.int(execution_request::REQ_ID);
            vec![protobuf(55, |w| w.i32(execution_details_end::REQ_ID, r))]
        }
        "108" => {
            let r = m.int(config_request::REQ_ID);
            vec![protobuf(110, |w| {
                w.i32(config_response::REQ_ID, r);
                w.msg(config_response::MESSAGES, |w| {
                    w.i32(message_config::ID, 7);
                    w.bool(message_config::ENABLED, true);
                });
                w.msg(config_response::API, |w| {
                    w.msg(api_config::SETTINGS, |w| {
                        w.bool(api_settings_config::READ_ONLY_API, true);
                        w.i32(api_settings_config::SOCKET_PORT, 7497);
                        w.str(api_settings_config::TRUSTED_I_PS, "10.0.0.1");
                    });
                });
            })]
        }
        "109" => {
            let r = m.int(update_config_request::REQ_ID);
            let read_only = m
                .msg(update_config_request::API)
                .and_then(|a| a.msg(api_config::SETTINGS))
                .map(|s| s.int(api_settings_config::READ_ONLY_API));
            vec![protobuf(111, |w| {
                w.i32(update_config_response::REQ_ID, r);
                w.str(update_config_response::STATUS, "SUCCESS");
                if read_only == Some(0) {
                    w.str(update_config_response::CHANGED_FIELDS, "readOnlyApi");
                }
                w.msg(update_config_response::WARNINGS, |w| {
                    w.i32(update_config_warning::MESSAGE_ID, 3);
                    w.str(update_config_warning::TITLE, "Read-only");
                });
            })]
        }
        _ => vec![],
    }
}

/// In-process fake TWS server for tests.
#[napi]
pub struct FakeTws {
    inner: tokio::sync::Mutex<Option<ibkit::tws::testing::FakeTws>>,
    port: u16,
    requests: Arc<parking_lot::Mutex<Vec<Vec<String>>>>,
}

#[napi]
pub async fn fake_tws(args: Option<Value>) -> Result<FakeTws> {
    let a: FakeArgs = from_json(args.unwrap_or(json!({})), "The fake TWS settings")?;
    let requests = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let seen = requests.clone();
    let rules = a.rules;
    let protobuf_config = a.protobuf_config;
    let responder: ibkit::tws::testing::Responder = Arc::new(move |req: &[String]| {
        seen.lock().push(req.to_vec());
        if protobuf_config {
            return config_answer(req);
        }
        let Some(rule) = rules.iter().find(|rule| rule.matches(req)) else {
            return Vec::new();
        };
        let reply = rule.reply.iter();
        reply
            .map(|fields| fields.iter().map(|f| fill(f, req)).collect())
            .collect()
    });
    let cfg = ibkit::tws::testing::FakeTwsConfig {
        server_version: a.server_version,
        next_valid_id: a.next_valid_id,
        accounts: a.accounts,
    };
    let inner = ibkit::tws::testing::FakeTws::with(cfg, responder).await;
    let port = inner.port();
    Ok(FakeTws {
        inner: tokio::sync::Mutex::new(Some(inner)),
        port,
        requests,
    })
}

#[napi]
impl FakeTws {
    #[napi(getter)]
    pub fn port(&self) -> u16 {
        self.port
    }
    /// Every request that the rules saw so far, as field lists (not the
    /// START_API of each connection).
    #[napi]
    pub fn requests(&self) -> Vec<Vec<String>> {
        self.requests.lock().clone()
    }
    /// The next request with message id `msg_id` since the last call,
    /// START_API included, or `null` after 4 s.
    #[napi]
    pub async fn next_request_with_id(&self, msg_id: i32) -> Option<Vec<String>> {
        let mut inner = self.inner.lock().await;
        let next = inner.as_mut()?.next_request_with_id(msg_id);
        tokio::time::timeout(Duration::from_secs(4), next)
            .await
            .ok()
    }
    /// The version range and connect options of the last client handshake,
    /// such as `"v100..178 +PACEAPI"`.
    #[napi]
    pub fn handshake(&self) -> Option<String> {
        self.inner.blocking_lock().as_ref()?.handshake()
    }
    /// Push one message (a list of fields) to connected clients.
    #[napi]
    pub fn send(&self, fields: Vec<String>) {
        if let Some(t) = self.inner.blocking_lock().as_ref() {
            t.send(fields);
        }
    }
    #[napi]
    pub fn close(&self) {
        self.inner.blocking_lock().take();
    }
}

/// IB's side of a FIX session for tests: it accepts each connection from
/// SenderCompID `CLIENT`, one at a time, and hands the client's messages to
/// the test.
#[napi]
pub struct FakeFix {
    port: u16,
    events: tokio::sync::Mutex<mpsc::UnboundedReceiver<FixEvent>>,
    handle: Arc<parking_lot::Mutex<Option<FixHandle>>>,
    server: tokio::task::JoinHandle<()>,
}

#[napi]
pub async fn fake_fix() -> Result<FakeFix> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| kind_error(ErrorKind::Connection.name(), e))?;
    let port = listener
        .local_addr()
        .map_err(|e| kind_error(ErrorKind::Connection.name(), e))?
        .port();
    let (tx, events) = mpsc::unbounded_channel();
    let handle = Arc::new(parking_lot::Mutex::new(None));
    let current = handle.clone();
    let server = tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let store = Box::new(MemoryStore::default());
            let (h, mut session) =
                ibkit_fix::run(socket, SessionConfig::acceptor("IB", "CLIENT"), store);
            *current.lock() = Some(h);
            // One session at a time: the next connection is accepted when
            // this one has ended.
            while let Some(e) = session.recv().await {
                let ended = matches!(e, FixEvent::Disconnected(_));
                if tx.send(e).is_err() {
                    return;
                }
                if ended {
                    break;
                }
            }
        }
    });
    Ok(FakeFix {
        port,
        events: tokio::sync::Mutex::new(events),
        handle,
        server,
    })
}

#[napi]
impl FakeFix {
    #[napi(getter)]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The next application message from the client as `{msgType,
    /// fields}`, or `null` when none arrives within `timeoutMs`.
    #[napi]
    pub async fn next(&self, timeout_ms: u32) -> Value {
        let mut events = self.events.lock().await;
        let wait = async {
            loop {
                match events.recv().await {
                    Some(FixEvent::App(m)) => {
                        return json!({"msgType": m.msg_type, "fields": m.fields});
                    }
                    Some(_) => {}
                    None => return Value::Null,
                }
            }
        };
        let timeout = Duration::from_millis(u64::from(timeout_ms));
        tokio::time::timeout(timeout, wait)
            .await
            .unwrap_or(Value::Null)
    }

    /// Send one application message to the client.
    #[napi]
    pub fn send(&self, msg_type: String, fields: Value) -> Result<()> {
        let mut m = Message::new(&msg_type);
        m.fields = from_json(fields, "The FIX fields ([tag, value] pairs)")?;
        let handle = self.handle.lock();
        let handle = handle.as_ref().ok_or_else(|| {
            kind_error(
                ErrorKind::Connection.name(),
                "no client is connected to the fake FIX acceptor; connect one first",
            )
        })?;
        handle
            .send(m)
            .map_err(|e| kind_error(ErrorKind::Connection.name(), e))
    }

    /// Drop the client's connection and wait until the session has ended.
    #[napi]
    pub async fn drop_connection(&self) {
        self.handle.lock().take();
        let mut events = self.events.lock().await;
        let ended = async {
            while !matches!(events.recv().await, Some(FixEvent::Disconnected(_)) | None) {}
        };
        let _ = tokio::time::timeout(Duration::from_secs(5), ended).await;
    }

    /// Stop accepting connections.
    #[napi]
    pub fn close(&self) {
        self.server.abort();
        self.handle.lock().take();
    }
}
