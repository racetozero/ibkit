//! The Web API client (`ibkit_web::Client`) for `@ibkit/node/web`. The
//! generated TypeScript methods all call `WebClientCore::call`, which
//! `web_api.rs` dispatches to the typed Rust method; the Rust core does the
//! HTTP, the authentication and the rate limits.

use crate::client::seconds;
use crate::stream::{Source, Stream};
use crate::{from_json, invalid, kind_error, to_json};
use base64::Engine;
use ibkit_web::ws::topics;
use ibkit_web::{Document, WebError, WsAuth, WsClient};
use napi::Result;
use napi_derive::napi;
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;

pub(crate) fn web_err(e: WebError) -> napi::Error {
    let message = e.to_string();
    match e {
        WebError::Invalid(m) => invalid(m),
        WebError::Status {
            method,
            url,
            status,
            body,
        } => kind_error(
            "HttpStatusError",
            json!({"method": method, "url": url, "status": status, "body": body, "message": message}),
        ),
        WebError::Decode {
            method,
            url,
            type_name,
            body,
            ..
        } => kind_error(
            "DecodeError",
            json!({"method": method, "url": url, "typeName": type_name, "body": body, "message": message}),
        ),
        WebError::Order(reason) => kind_error(
            "WebOrderRejectedError",
            json!({"reason": reason, "message": message}),
        ),
        WebError::OAuth(_) => kind_error("OAuthError", message),
        other => kind_error(other.kind().name(), other),
    }
}

/// The base64 text of `bytes`, which JSON cannot hold.
pub(crate) fn base64(bytes: Vec<u8>) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A document answer as `{type: 'json', value}` or `{type: 'file',
/// contentType, bytes}` (bytes in base64).
pub(crate) fn document<T: Serialize>(doc: Document<T>) -> Result<Value> {
    Ok(match doc {
        Document::Json(value) => json!({"type": "json", "value": to_json(&value)?}),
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
    /// The Flex Web Service; `null` for IBKR's.
    flex_url: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StreamArgs {
    session: Option<String>,
    oauth_token: Option<String>,
    bearer_token: Option<String>,
    accept_invalid_certs: bool,
    /// Seconds; `null` for none.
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

/// A Web API client (`ibkit_web::Client`).
#[napi]
pub struct WebClientCore {
    client: ibkit_web::Client,
}

#[napi]
impl WebClientCore {
    #[napi(constructor)]
    pub fn new(args: Value) -> Result<Self> {
        let a: ClientArgs = from_json(args, "The Web API client options")?;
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
        let mut cfg = ibkit_web::WebConfig {
            base_url: a.base_url,
            accept_invalid_certs: a.accept_invalid_certs,
            timeout: seconds(a.timeout, "timeout")?,
            oauth,
            oauth2,
            pacing: a.pacing,
            ..Default::default()
        };
        if let Some(url) = a.flex_url {
            cfg.flex_url = url;
        }
        Ok(Self {
            client: ibkit_web::Client::new(cfg).map_err(web_err)?,
        })
    }

    /// The method `op` (`namespace.method`) with `args` in their serde form.
    #[napi]
    pub async fn call(&self, op: String, args: Vec<Value>) -> Result<Value> {
        crate::web_api::call(&self.client, &op, args).await
    }

    /// Any request to a `/v1/api` path (`Client::request`).
    #[napi]
    pub async fn request(
        &self,
        method: String,
        path: String,
        query: Value,
        body: Value,
    ) -> Result<Value> {
        let method = ibkit_web::client::parse_method(&method).map_err(web_err)?;
        let query = query_pairs(query)?;
        let body = (!body.is_null()).then_some(body);
        let answer = self
            .client
            .request(method, &path, &query, body.as_ref())
            .await;
        answer.map_err(web_err)
    }

    /// Any request to a `/gw/api` path (`Client::gw_request`).
    #[napi]
    pub async fn gw_request(
        &self,
        method: String,
        path: String,
        query: Value,
        body: Value,
    ) -> Result<Value> {
        let method = ibkit_web::client::parse_method(&method).map_err(web_err)?;
        let query = query_pairs(query)?;
        let body = (!body.is_null()).then_some(body);
        let answer = self
            .client
            .gw_request(method, &path, &query, body.as_ref())
            .await;
        answer.map_err(web_err)
    }

    /// `Session::keep_alive` every `every` seconds.
    #[napi]
    pub fn keep_alive(&self, every: f64) -> Result<KeepAliveCore> {
        let every = Duration::try_from_secs_f64(every).map_err(|_| {
            invalid(format!(
                "keepAlive got {every} seconds; give a positive number of seconds, for example 60"
            ))
        })?;
        // The keep-alive task runs on the addon's runtime.
        let guard =
            napi::bindgen_prelude::block_on(async { self.client.session().keep_alive(every) });
        Ok(KeepAliveCore {
            guard: parking_lot::Mutex::new(Some(guard.map_err(web_err)?)),
        })
    }

    /// `Client::stream`: the WebSocket with this client's session.
    #[napi]
    pub async fn stream(&self, args: Value) -> Result<WebStreamCore> {
        let a: StreamArgs = from_json(args, "The stream options")?;
        let duration = |v: Option<f64>, name: &str| v.map(|v| seconds(v, name)).transpose();
        let options = WsAuth {
            session: a.session,
            oauth_token: a.oauth_token,
            bearer_token: a.bearer_token,
            accept_invalid_certs: a.accept_invalid_certs,
            heartbeat: duration(a.heartbeat, "heartbeat")?,
            confirm_timeout: duration(a.confirm_timeout, "confirmTimeout")?,
            renew_market_data: duration(a.renew_market_data, "renewMarketData")?,
        };
        let ws = self.client.stream(options).await.map_err(web_err)?;
        Ok(WebStreamCore {
            sender: parking_lot::Mutex::new(Some(ws.sender())),
            messages: Stream::new(ws),
        })
    }

    /// `Flex::statement`.
    #[napi]
    pub async fn flex_statement(
        &self,
        token: String,
        query_id: String,
        period: Value,
    ) -> Result<String> {
        let period: FlexPeriodArg = from_json(period, "The Flex period")?;
        let period = match &period {
            FlexPeriodArg::Saved => ibkit_web::flex::FlexPeriod::Saved,
            FlexPeriodArg::Range { from, to } => ibkit_web::flex::FlexPeriod::Range { from, to },
            FlexPeriodArg::Days(n) => ibkit_web::flex::FlexPeriod::Days(*n),
        };
        let flex = self.client.flex();
        flex.statement(&token, &query_id, period)
            .await
            .map_err(web_err)
    }

    #[napi]
    pub fn live_session_token(&self) -> Option<String> {
        self.client.live_session_token()
    }
}

/// Query pairs from an object; a `null` value is left out.
fn query_pairs(query: Value) -> Result<Vec<(String, String)>> {
    let query = match query {
        Value::Null => serde_json::Map::new(),
        other => from_json(other, "The query (an object of values)")?,
    };
    Ok(query
        .into_iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| match v {
            Value::String(s) => (k, s),
            other => (k, other.to_string()),
        })
        .collect())
}

/// The session keep-alive (`ibkit_web::api::KeepAlive`); dropping it stops it.
#[napi]
pub struct KeepAliveCore {
    guard: parking_lot::Mutex<Option<ibkit_web::api::KeepAlive>>,
}

#[napi]
impl KeepAliveCore {
    #[napi]
    pub fn close(&self) {
        self.guard.lock().take();
    }
}

impl Source for WsClient {
    async fn pull(&mut self) -> Option<Result<Value>> {
        let m = self.recv().await?;
        Some(Ok(
            json!({"topic": m.topic, "args": m.args, "data": m.data}),
        ))
    }
}

/// The Web API WebSocket: its messages and its subscriptions. The socket
/// closes when the `WsClient` and every `WsSender` are dropped, so `close`
/// drops both.
#[napi]
pub struct WebStreamCore {
    sender: parking_lot::Mutex<Option<ibkit_web::WsSender>>,
    messages: Stream<WsClient>,
}

fn strs(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

fn ws_err(e: ibkit_web::ws::WsError) -> napi::Error {
    kind_error(e.kind().name(), e)
}

#[napi]
impl WebStreamCore {
    /// The next message as `{topic, args, data}`, or `null` once closed.
    #[napi]
    pub async fn next(&self) -> Result<Value> {
        self.messages.next().await
    }

    /// Close the WebSocket; a pending `next` resolves with `null`.
    #[napi]
    pub fn close(&self) {
        self.sender.lock().take();
        self.messages.close();
    }

    /// Send a raw frame or a subscription by name.
    #[napi]
    pub fn call(&self, method: String, args: Vec<Value>) -> Result<Value> {
        let sender = self.sender.lock();
        let s = sender.as_ref().ok_or_else(|| {
            kind_error(
                ibkit::ErrorKind::Connection.name(),
                "the WebSocket is closed; open a new one with web.stream()",
            )
        })?;
        dispatch!(method, args, "The WebSocket", {
            "send" => |text: String| s.send(text).map_err(ws_err)?,
            "subscribeMarketData" => |conid: i64, fields: Vec<String>| s.subscribe_market_data(conid, &strs(&fields)).map_err(ws_err)?,
            "unsubscribeMarketData" => |conid: i64| s.unsubscribe_market_data(conid).map_err(ws_err)?,
            "subscribeOrders" => |filters: Vec<String>| s.subscribe_orders(&strs(&filters)).map_err(ws_err)?,
            "subscribePnl" => | | s.subscribe_pnl().map_err(ws_err)?,
            "subscribeTrades" => |realtime_updates_only: bool, days: Option<u8>| s.subscribe_trades(realtime_updates_only, days).map_err(ws_err)?,
            "subscribeAccountSummary" => |account_id: String| s.subscribe_account_summary(&account_id).map_err(ws_err)?,
            "subscribeAccountLedger" => |account_id: String| s.subscribe_account_ledger(&account_id).map_err(ws_err)?,
            "subscribeBookTrader" => |account_id: String, conid: i64, exchange: Option<String>|
                s.subscribe_book_trader(&account_id, conid, exchange.as_deref()).map_err(ws_err)?,
            "exerciseOptions" => |conid: i64| s.exercise_options(conid).map_err(ws_err)?,
            "subscribeMarketHistory" => |conid: i64, params: Value| s.send(topics::market_history(conid, &params)).map_err(ws_err)?,
            "unsubscribeMarketHistory" => |server_id: String| s.send(topics::market_history_unsubscribe(&server_id)).map_err(ws_err)?,
            "unsubscribeBookTrader" => |account_id: String| s.send(topics::book_trader_unsubscribe(&account_id)).map_err(ws_err)?,
            "unsubscribeOrders" => | | s.send(topics::orders_unsubscribe()).map_err(ws_err)?,
            "unsubscribeTrades" => | | s.send(topics::trades_unsubscribe()).map_err(ws_err)?,
            "unsubscribePnl" => | | s.send(topics::pnl_unsubscribe()).map_err(ws_err)?,
            "unsubscribeAccountSummary" => |account_id: String| s.send(topics::account_summary_unsubscribe(&account_id)).map_err(ws_err)?,
            "unsubscribeAccountLedger" => |account_id: String| s.send(topics::account_ledger_unsubscribe(&account_id)).map_err(ws_err)?,
            "submitExercise" => |id: String, user_action: String, quantity: Option<f64>, make_final: bool|
                s.send(topics::exercise_options_input(&id, &user_action, quantity, make_final)).map_err(ws_err)?,
        })
    }
}
