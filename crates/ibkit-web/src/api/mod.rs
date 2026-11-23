//! The typed Web API client: every operation of IBKR's Web API, grouped by
//! what you do with it, with typed requests and answers.
//!
//! ```no_run
//! # async fn demo() -> ibkit_web::client::Result<()> {
//! let client = ibkit_web::Client::gateway(ibkit_web::GATEWAY_URL)?;
//! client.session().init(Some(true), Some(false)).await?;
//! for account in client.accounts().list().await?.accounts.unwrap_or_default() {
//!     println!("{account}");
//! }
//! # Ok(()) }
//! ```
//!
//! The namespaces ([`Orders`], [`Portfolio`], [`Banking`], ...) and the
//! types in [`models`] are generated from IBKR's OpenAPI documents by
//! `scripts/gen_web_api.py`; `api-map/web.toml` names the method of each
//! operation. The flows that the documents cannot express are written by
//! hand in `flows.rs`: answering order questions, OAuth session start, the
//! session keep-alive, the WebSocket and the Flex Web Service.
//!
//! Answers are decoded leniently, because IBKR does not always send what
//! its documents say: a number may arrive as a string and the reverse, an
//! unknown enum value becomes `Other`, and fields that the documents do not
//! list are kept in each struct's `extra` map.

mod flows;
mod generated;
pub(crate) mod wire;

pub use flows::{Flex, KeepAlive};
pub use generated::*;

use crate::client::{Method, Result, WebClient, WebConfig};
use serde_json::Value;
use std::sync::Arc;

/// A client of IBKR's Web API. Cheap to clone; every clone shares the
/// session, the cookies, the OAuth tokens and the rate limits.
///
/// Named like `ibkit::Client`, the TWS API client: each crate's `Client` is
/// its typed entry point, and the crate path tells them apart.
#[derive(Clone)]
pub struct Client {
    pub(crate) web: Arc<WebClient>,
}

impl Client {
    pub fn new(cfg: WebConfig) -> Result<Self> {
        Ok(Self::from_web_client(Arc::new(WebClient::new(cfg)?)))
    }

    /// Client for the local Client Portal Gateway at `base_url` (for
    /// example [`crate::GATEWAY_URL`]).
    pub fn gateway(base_url: &str) -> Result<Self> {
        Ok(Self::from_web_client(Arc::new(WebClient::gateway(
            base_url,
        )?)))
    }

    /// The typed API over an existing request core, which keeps its
    /// session and tokens.
    pub fn from_web_client(web: Arc<WebClient>) -> Self {
        Self { web }
    }

    /// The request core: base URL, authentication and rate limits.
    pub fn compat(&self) -> &Arc<WebClient> {
        &self.web
    }

    /// The current OAuth 1.0a live session token or OAuth 2.0 bearer token,
    /// once the session has started and until the token expires.
    pub fn live_session_token(&self) -> Option<String> {
        self.web.live_session_token()
    }

    /// When that token expires, in milliseconds since the epoch; 0 before
    /// the session starts.
    pub fn live_session_token_expiration(&self) -> i64 {
        self.web.live_session_token_expiration()
    }

    /// Send any request to a `/v1/api` path and return the JSON answer,
    /// for an endpoint that this API does not have.
    pub async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&Value>,
    ) -> Result<Value> {
        self.web.request(method, path, query, body).await
    }

    /// Send any request to a `/gw/api` path with the OAuth 2.0 access
    /// token (see [`WebClient::gw_request`]).
    pub async fn gw_request(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&Value>,
    ) -> Result<Value> {
        self.web.gw_request(method, path, query, body).await
    }
}

/// An answer that is JSON or a file, depending on the format the request
/// asked for (statements, tax documents and trade confirmations).
#[derive(Clone, Debug, PartialEq)]
pub enum Document<T> {
    Json(T),
    File {
        content_type: String,
        bytes: Vec<u8>,
    },
}
