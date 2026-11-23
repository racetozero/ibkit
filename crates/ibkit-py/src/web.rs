//! Cores of the `ibkit.web` API over `ibkit_web::Client`.
//!
//! The generated Python methods all call `WebClientCore::call`, which the
//! generated `web_api.rs` dispatches to the typed Rust method; the Rust core
//! does the HTTP, the authentication and the rate limits. Values cross as
//! their camelCase serde form, as in the TWS and FIX cores.

use crate::client::{run, seconds};
use crate::errors::{
    DecodeError, HttpStatusError, InvalidArgumentError, OAuthError, WebOrderRejectedError,
};
use crate::{from_py, kind_err, to_py};
use base64::Engine;
use ibkit_web::ws::topics;
use ibkit_web::{Document, WebError, WsAuth, WsClient};
use pyo3::prelude::*;
use pyo3_async_runtimes::tokio::get_runtime;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

pub(crate) fn web_err(e: WebError) -> PyErr {
    let message = e.to_string();
    match e {
        WebError::Invalid(m) => InvalidArgumentError::new_err(m),
        WebError::Status {
            method,
            url,
            status,
            body,
        } => HttpStatusError::new_err((method, url, status, body)),
        WebError::Decode {
            method,
            url,
            type_name,
            body,
            ..
        } => DecodeError::new_err((message, method, url, type_name, body)),
        WebError::Order(reason) => WebOrderRejectedError::new_err(reason),
        WebError::OAuth(_) => OAuthError::new_err(message),
        other => kind_err(other.kind(), message),
    }
}

/// Argument `index` of `op` in its serde form.
pub(crate) fn arg<T: DeserializeOwned>(
    args: &mut std::vec::IntoIter<Value>,
    index: &mut usize,
    op: &str,
) -> PyResult<T> {
    *index += 1;
    serde_json::from_value(args.next().unwrap_or(Value::Null)).map_err(|e| {
        InvalidArgumentError::new_err(format!(
            "argument {index} of {op} is not valid: {e}; pass the type that the Python method names"
        ))
    })
}

pub(crate) fn to_value<T: Serialize + ?Sized>(v: &T) -> PyResult<Value> {
    serde_json::to_value(v).map_err(|e| {
        InvalidArgumentError::new_err(format!(
            "an answer cannot be written as JSON: {e}; report it to ibkit"
        ))
    })
}

/// The base64 text of `bytes`, which JSON cannot hold.
pub(crate) fn base64(bytes: Vec<u8>) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A document answer as `{type: 'json', value}` or `{type: 'file',
/// contentType, bytes}` (bytes in base64).
pub(crate) fn document<T: Serialize>(doc: Document<T>) -> PyResult<Value> {
    Ok(match doc {
        Document::Json(value) => json!({"type": "json", "value": to_value(&value)?}),
        Document::File {
            content_type,
            bytes,
        } => json!({"type": "file", "contentType": content_type, "bytes": base64(bytes)}),
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthArgs {
    consumer_key: String,
    access_token: String,
    access_token_secret: String,
    encryption_key: String,
    signature_key: String,
    dh_prime: String,
    #[serde(default)]
    dh_generator: Option<u32>,
    #[serde(default)]
    realm: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuth2Args {
    client_id: String,
    key_id: String,
    credential: String,
    private_key: String,
    ip: String,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    auth_url: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientArgs {
    base_url: String,
    accept_invalid_certs: bool,
    /// Seconds.
    timeout: f64,
    oauth: Option<OAuthArgs>,
    oauth2: Option<OAuth2Args>,
    pacing: bool,
    /// `None` for IBKR's Flex Web Service.
    flex_url: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StreamArgs {
    session: Option<String>,
    oauth_token: Option<String>,
    bearer_token: Option<String>,
    accept_invalid_certs: bool,
    /// Seconds; `None` for none.
    heartbeat: Option<f64>,
    confirm_timeout: Option<f64>,
    renew_market_data: Option<f64>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum FlexPeriodArg {
    Saved,
    Range { from: String, to: String },
    Days(u16),
}

/// Query pairs from a mapping; a `None` value is left out.
fn query_pairs(query: serde_json::Map<String, Value>) -> Vec<(String, String)> {
    query
        .into_iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| match v {
            Value::String(s) => (k, s),
            other => (k, other.to_string()),
        })
        .collect()
}

/// A Web API client (`ibkit_web::Client`).
#[pyclass(frozen, module = "ibkit._ibkit")]
pub struct WebClientCore(ibkit_web::Client);

#[pymethods]
impl WebClientCore {
    /// A client from the camelCase options of `ibkit.web.connect`.
    #[new]
    fn new(options: &Bound<'_, PyAny>) -> PyResult<Self> {
        let a: ClientArgs = from_py(options, "the Web API client options")?;
        let oauth = a.oauth.map(|a| {
            let mut cfg = ibkit_web::OAuthConfig::new(
                &a.consumer_key,
                &a.access_token,
                &a.access_token_secret,
                &a.encryption_key,
                &a.signature_key,
                &a.dh_prime,
            );
            if let Some(g) = a.dh_generator {
                cfg.dh_generator = g;
            }
            if let Some(r) = a.realm {
                cfg.realm = r;
            }
            cfg
        });
        let oauth2 = a.oauth2.map(|a| {
            let mut cfg = ibkit_web::OAuth2Config::new(
                &a.client_id,
                &a.key_id,
                &a.credential,
                &a.private_key,
                &a.ip,
            );
            if let Some(scope) = a.scope {
                cfg.scope = scope;
            }
            if let Some(url) = a.auth_url {
                cfg.auth_url = url;
            }
            cfg
        });
        let cfg = ibkit_web::WebConfig {
            base_url: a.base_url,
            accept_invalid_certs: a.accept_invalid_certs,
            timeout: seconds("timeout", a.timeout)?,
            oauth,
            oauth2,
            pacing: a.pacing,
            flex_url: a
                .flex_url
                .unwrap_or_else(|| ibkit_web::flex::FLEX_URL.into()),
        };
        Ok(Self(ibkit_web::Client::new(cfg).map_err(web_err)?))
    }

    /// The method `op` (`namespace.method`) with `args` in their serde form.
    #[pyo3(signature = (op, args, blocking))]
    fn call(
        &self,
        py: Python<'_>,
        op: &str,
        args: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let args: Vec<Value> = from_py(args, "the arguments")?;
        let answer = crate::web_api::call(&self.0, op, args)?;
        run(py, blocking, async move {
            let out = answer.await?;
            Python::attach(|py| to_py(py, &out))
        })
    }

    /// Any request to a `/v1/api` path (`Client::request`), or to a `/gw/api`
    /// path with `gw` (`Client::gw_request`).
    #[pyo3(signature = (method, path, query, body, gw, blocking))]
    fn request(
        &self,
        py: Python<'_>,
        method: &str,
        path: String,
        query: &Bound<'_, PyAny>,
        body: &Bound<'_, PyAny>,
        gw: bool,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let method = ibkit_web::client::parse_method(method).map_err(web_err)?;
        let query = query_pairs(from_py(query, "the query (a mapping of values)")?);
        let body: Value = from_py(body, "the body")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let body = (!body.is_null()).then_some(body);
            let answer = if gw {
                client
                    .gw_request(method, &path, &query, body.as_ref())
                    .await
            } else {
                client.request(method, &path, &query, body.as_ref()).await
            };
            let answer = answer.map_err(web_err)?;
            Python::attach(|py| to_py(py, &answer))
        })
    }

    /// `Session::keep_alive` every `every` seconds.
    fn keep_alive(&self, every: f64) -> PyResult<KeepAliveCore> {
        let every = Duration::try_from_secs_f64(every).map_err(|_| {
            InvalidArgumentError::new_err(format!(
                "keep_alive got {every} seconds; give a positive number of seconds, for example 60"
            ))
        })?;
        // The keep-alive task runs on the extension's runtime.
        let guard = get_runtime().block_on(async { self.0.session().keep_alive(every) });
        Ok(KeepAliveCore(Mutex::new(Some(guard.map_err(web_err)?))))
    }

    /// `Client::stream`: the WebSocket with this client's session.
    #[pyo3(signature = (options, blocking))]
    fn stream(
        &self,
        py: Python<'_>,
        options: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let a: StreamArgs = from_py(options, "the stream options")?;
        let duration = |v: Option<f64>, name: &str| v.map(|v| seconds(name, v)).transpose();
        let options = WsAuth {
            session: a.session,
            oauth_token: a.oauth_token,
            bearer_token: a.bearer_token,
            accept_invalid_certs: a.accept_invalid_certs,
            heartbeat: duration(a.heartbeat, "heartbeat")?,
            confirm_timeout: duration(a.confirm_timeout, "confirm_timeout")?,
            renew_market_data: duration(a.renew_market_data, "renew_market_data")?,
        };
        let client = self.0.clone();
        run(py, blocking, async move {
            let ws = client.stream(options).await.map_err(web_err)?;
            let core = WebStreamCore {
                sender: ws.sender(),
                ws: Arc::new(tokio::sync::Mutex::new(Some(ws))),
                closed: watch::Sender::new(false),
            };
            Python::attach(|py| Ok(Py::new(py, core)?.into_any()))
        })
    }

    /// `Flex::statement`.
    #[pyo3(signature = (token, query_id, period, blocking))]
    fn flex_statement(
        &self,
        py: Python<'_>,
        token: String,
        query_id: String,
        period: &Bound<'_, PyAny>,
        blocking: bool,
    ) -> PyResult<Py<PyAny>> {
        let period: FlexPeriodArg = from_py(period, "the Flex period")?;
        let client = self.0.clone();
        run(py, blocking, async move {
            let period = match &period {
                FlexPeriodArg::Saved => ibkit_web::flex::FlexPeriod::Saved,
                FlexPeriodArg::Range { from, to } => {
                    ibkit_web::flex::FlexPeriod::Range { from, to }
                }
                FlexPeriodArg::Days(n) => ibkit_web::flex::FlexPeriod::Days(*n),
            };
            let xml = client
                .flex()
                .statement(&token, &query_id, period)
                .await
                .map_err(web_err)?;
            Python::attach(|py| to_py(py, &xml))
        })
    }

    fn live_session_token(&self) -> Option<String> {
        self.0.live_session_token()
    }
}

/// The session keep-alive (`ibkit_web::api::KeepAlive`); `close` stops it.
#[pyclass(frozen, module = "ibkit._ibkit")]
pub struct KeepAliveCore(Mutex<Option<ibkit_web::api::KeepAlive>>);

#[pymethods]
impl KeepAliveCore {
    fn close(&self) {
        self.0.lock().expect("keep-alive lock").take();
    }
}

fn ws_err(e: ibkit_web::ws::WsError) -> PyErr {
    kind_err(e.kind(), e.to_string())
}

/// The Web API WebSocket: its messages and its subscriptions. `next` holds
/// the lock while it waits; `close` makes it end and release it.
#[pyclass(frozen, module = "ibkit._ibkit")]
pub struct WebStreamCore {
    sender: ibkit_web::WsSender,
    ws: Arc<tokio::sync::Mutex<Option<WsClient>>>,
    closed: watch::Sender<bool>,
}

#[pymethods]
impl WebStreamCore {
    /// The next message as `{topic, args, data}`, or `None` once closed.
    #[pyo3(signature = (blocking))]
    fn next(&self, py: Python<'_>, blocking: bool) -> PyResult<Py<PyAny>> {
        let ws = self.ws.clone();
        let mut closed = self.closed.subscribe();
        run(py, blocking, async move {
            let message = {
                let mut ws = ws.lock().await;
                match ws.as_mut() {
                    None => None,
                    Some(ws) => tokio::select! {
                        m = ws.recv() => m,
                        _ = closed.wait_for(|closed| *closed) => None,
                    },
                }
            };
            let value = message.map(|m| json!({"topic": m.topic, "args": m.args, "data": m.data}));
            Python::attach(|py| to_py(py, &value))
        })
    }

    /// Close the WebSocket; a pending `next` returns `None`.
    fn close(&self, py: Python<'_>) {
        self.closed.send_replace(true);
        py.detach(|| self.ws.blocking_lock().take());
    }

    fn send(&self, text: String) -> PyResult<()> {
        self.sender.send(text).map_err(ws_err)
    }

    fn subscribe_market_data(&self, conid: i64, fields: Vec<String>) -> PyResult<()> {
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        self.sender
            .subscribe_market_data(conid, &fields)
            .map_err(ws_err)
    }

    fn unsubscribe_market_data(&self, conid: i64) -> PyResult<()> {
        self.sender.unsubscribe_market_data(conid).map_err(ws_err)
    }

    fn subscribe_orders(&self, filters: Vec<String>) -> PyResult<()> {
        let filters: Vec<&str> = filters.iter().map(String::as_str).collect();
        self.sender.subscribe_orders(&filters).map_err(ws_err)
    }

    fn subscribe_pnl(&self) -> PyResult<()> {
        self.sender.subscribe_pnl().map_err(ws_err)
    }

    #[pyo3(signature = (realtime_updates_only, days))]
    fn subscribe_trades(&self, realtime_updates_only: bool, days: Option<u8>) -> PyResult<()> {
        self.sender
            .subscribe_trades(realtime_updates_only, days)
            .map_err(ws_err)
    }

    fn subscribe_account_summary(&self, account_id: &str) -> PyResult<()> {
        self.sender
            .subscribe_account_summary(account_id)
            .map_err(ws_err)
    }

    fn subscribe_account_ledger(&self, account_id: &str) -> PyResult<()> {
        self.sender
            .subscribe_account_ledger(account_id)
            .map_err(ws_err)
    }

    #[pyo3(signature = (account_id, conid, exchange))]
    fn subscribe_book_trader(
        &self,
        account_id: &str,
        conid: i64,
        exchange: Option<&str>,
    ) -> PyResult<()> {
        self.sender
            .subscribe_book_trader(account_id, conid, exchange)
            .map_err(ws_err)
    }

    fn exercise_options(&self, conid: i64) -> PyResult<()> {
        self.sender.exercise_options(conid).map_err(ws_err)
    }

    /// `params` holds exchange, period, bar, outsideRth, source and format.
    fn subscribe_market_history(&self, conid: i64, params: &Bound<'_, PyAny>) -> PyResult<()> {
        let params: Value = from_py(params, "the market history parameters")?;
        self.sender
            .send(topics::market_history(conid, &params))
            .map_err(ws_err)
    }

    fn unsubscribe_market_history(&self, server_id: &str) -> PyResult<()> {
        self.sender
            .send(topics::market_history_unsubscribe(server_id))
            .map_err(ws_err)
    }

    fn unsubscribe_book_trader(&self, account_id: &str) -> PyResult<()> {
        self.sender
            .send(topics::book_trader_unsubscribe(account_id))
            .map_err(ws_err)
    }

    fn unsubscribe_orders(&self) -> PyResult<()> {
        self.sender
            .send(topics::orders_unsubscribe())
            .map_err(ws_err)
    }

    fn unsubscribe_trades(&self) -> PyResult<()> {
        self.sender
            .send(topics::trades_unsubscribe())
            .map_err(ws_err)
    }

    fn unsubscribe_pnl(&self) -> PyResult<()> {
        self.sender.send(topics::pnl_unsubscribe()).map_err(ws_err)
    }

    fn unsubscribe_account_summary(&self, account_id: &str) -> PyResult<()> {
        self.sender
            .send(topics::account_summary_unsubscribe(account_id))
            .map_err(ws_err)
    }

    fn unsubscribe_account_ledger(&self, account_id: &str) -> PyResult<()> {
        self.sender
            .send(topics::account_ledger_unsubscribe(account_id))
            .map_err(ws_err)
    }

    #[pyo3(signature = (id, user_action, quantity, make_final))]
    fn submit_exercise(
        &self,
        id: &str,
        user_action: &str,
        quantity: Option<f64>,
        make_final: bool,
    ) -> PyResult<()> {
        self.sender
            .send(topics::exercise_options_input(
                id,
                user_action,
                quantity,
                make_final,
            ))
            .map_err(ws_err)
    }
}
