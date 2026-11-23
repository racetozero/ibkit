//! Flows that IBKR's OpenAPI documents cannot express, written by hand in
//! the style of the generated namespaces: answering order questions, OAuth
//! session start, the session keep-alive, the WebSocket, the Flex Web
//! Service, and three endpoints that neither document has.

use super::{Auth, Client, Market, Orders, Scanner, Session, models};
use crate::client::{Body, Result, Route, WebError, json_or_text};
use crate::flex::{self, FlexPeriod};
use crate::ws::{WsAuth, WsClient};
use reqwest::Method;
use serde_json::Value;
use std::time::Duration;

impl Orders<'_> {
    /// Place orders and confirm each question that IBKR asks about them
    /// (for example "price exceeds the 3% constraint"), at most
    /// `max_replies` times. Returns the placed orders (`order_id`,
    /// `order_status`).
    ///
    /// To skip a question every time, suppress its message id with
    /// [`Orders::suppress_replies`].
    pub async fn place_confirmed(
        &self,
        account_id: &str,
        orders: &[models::SingleOrderSubmissionRequest],
        max_replies: usize,
    ) -> Result<Vec<models::OrderAnswer>> {
        let problem = |error: Option<String>, text: Option<String>, all: &dyn std::fmt::Debug| {
            WebError::Order(error.or(text).unwrap_or_else(|| format!("{all:?}")))
        };
        let mut answers = match self.place(account_id, orders).await? {
            models::OrdersPlaceResponse::List(answers) => answers,
            models::OrdersPlaceResponse::Object(p) => {
                return Err(problem(p.error.clone(), p.text.clone(), &p));
            }
        };
        for _ in 0..max_replies {
            let Some(id) = answers
                .iter()
                .find(|a| a.message.is_some())
                .and_then(|a| a.id.clone())
            else {
                return Ok(answers);
            };
            answers = match self.reply(&id, true).await? {
                models::OrdersReplyResponse::List(answers) => answers,
                models::OrdersReplyResponse::Object(p) => {
                    return Err(problem(p.error.clone(), p.text.clone(), &p));
                }
            };
        }
        match answers.iter().find(|a| a.message.is_some()) {
            Some(question) => Err(WebError::Invalid(format!(
                "the orders still need confirmation after {max_replies} replies (question {:?}: {:?}); allow more replies, or suppress those message ids (suppress replies) so IBKR stops asking",
                question.id.as_deref().unwrap_or_default(),
                question.message.as_deref().unwrap_or_default()
            ))),
            None => Ok(answers),
        }
    }
}

impl Auth<'_> {
    /// Start an OAuth 1.0a session: derive the live session token with
    /// Diffie-Hellman, then open the brokerage session. Needs
    /// [`crate::WebConfig::oauth`] credentials.
    pub async fn oauth1_init(&self, compete: bool) -> Result<models::BrokerageSessionStatus> {
        self.client.web.oauth_live_session_token().await?;
        self.client.session().init(Some(true), Some(compete)).await
    }

    /// Start an OAuth 2.0 session: get an access token with a signed client
    /// assertion, create the SSO session, then open the brokerage session.
    /// Needs [`crate::WebConfig::oauth2`] credentials.
    pub async fn oauth2_init(&self, compete: bool) -> Result<models::BrokerageSessionStatus> {
        self.client.web.oauth2_bearer_token().await?;
        self.client.session().init(Some(true), Some(compete)).await
    }

    /// Third-party OAuth 1.0a, step 1: a temporary request token for the
    /// user to authorize at IBKR (`POST /v1/api/oauth/request_token`,
    /// RSA-SHA256, `oauth_callback=oob`).
    pub async fn request_token(&self) -> Result<String> {
        self.client.web.oauth_request_token().await
    }

    /// Third-party OAuth 1.0a, step 3: exchange the authorized request
    /// token and the verifier that IBKR showed the user for a permanent
    /// access token (`POST /v1/api/oauth/access_token`).
    pub async fn access_token(
        &self,
        request_token: &str,
        verifier: &str,
    ) -> Result<models::AuthAccessTokenResponse> {
        let answer = self
            .client
            .web
            .oauth_access_token(request_token, verifier)
            .await?;
        serde_json::from_value(answer.clone()).map_err(|source| WebError::Decode {
            method: "POST".into(),
            url: "oauth/access_token".into(),
            type_name: std::any::type_name::<models::AuthAccessTokenResponse>(),
            source,
            body: answer.to_string(),
        })
    }
}

/// Sends `POST /tickle` until it is dropped. See [`Session::keep_alive`].
#[derive(Debug)]
pub struct KeepAlive {
    task: tokio::task::JoinHandle<()>,
}

impl Drop for KeepAlive {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Session<'_> {
    /// Keep the session alive: send `POST /tickle` every `every` (IBKR
    /// closes a session after about 5 minutes without requests; once a
    /// minute is usual) until the returned guard is dropped. A failed
    /// tickle is logged with `tracing` and the next one is sent on time.
    /// Call it inside a Tokio runtime.
    pub fn keep_alive(&self, every: Duration) -> Result<KeepAlive> {
        if every.is_zero() {
            return Err(WebError::Invalid(
                "the session keep-alive got an interval of 0, but it needs a positive one; give for example 60 seconds".into(),
            ));
        }
        let web = self.client.web.clone();
        let task = tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            loop {
                tick.tick().await;
                let sent = web
                    .exchange(Route::Session, Method::POST, "tickle", &[], Body::Empty)
                    .await;
                if let Err(error) = sent {
                    tracing::warn!(%error, "the session keep-alive (POST /tickle) failed");
                }
            }
        });
        Ok(KeepAlive { task })
    }
}

impl Client {
    /// Open the WebSocket (`wss://<host>/v1/api/ws`) with this client's
    /// session. `options` sets heartbeats, the session confirmation wait and
    /// market data renewal; credentials that it leaves `None` come from the
    /// client: the session id from `POST /tickle`, the OAuth 1.0a access
    /// token, or the OAuth 2.0 bearer token.
    pub async fn stream(&self, mut options: WsAuth) -> Result<WsClient> {
        let cfg = self.web.config();
        if options.session.is_none() {
            let answer = self
                .web
                .exchange(Route::Session, Method::POST, "tickle", &[], Body::Empty)
                .await?;
            options.session = json_or_text(&answer.body)["session"]
                .as_str()
                .map(String::from);
        }
        if let Some(oauth) = &cfg.oauth {
            options
                .oauth_token
                .get_or_insert_with(|| oauth.access_token.clone());
        }
        if cfg.oauth2.is_some() && options.bearer_token.is_none() {
            options.bearer_token = self.web.live_session_token();
        }
        options.accept_invalid_certs |= cfg.accept_invalid_certs;
        let base = cfg.base_url.trim_end_matches('/');
        let url = match base.split_once("://") {
            Some(("https", rest)) => format!("wss://{rest}/ws"),
            Some(("http", rest)) => format!("ws://{rest}/ws"),
            _ => {
                return Err(WebError::Invalid(format!(
                    "the base URL {base:?} is not http:// or https://; set the base URL of the client to, for example, {:?}",
                    crate::GATEWAY_URL
                )));
            }
        };
        Ok(WsClient::connect(&url, options).await?)
    }

    /// The Flex Web Service (Flex query statements). It uses a Flex token,
    /// not the Web API session.
    pub fn flex(&self) -> Flex<'_> {
        Flex { client: self }
    }
}

/// The Flex Web Service: statements of saved Flex queries.
#[derive(Clone, Copy)]
pub struct Flex<'a> {
    client: &'a Client,
}

impl Flex<'_> {
    /// The statement of Flex query `query_id` for `period`, as XML, from
    /// the Flex Web Service at [`crate::WebConfig::flex_url`]. Polls up to
    /// 10 times, 5 s apart, while IBKR builds it.
    pub async fn statement(
        &self,
        token: &str,
        query_id: &str,
        period: FlexPeriod<'_>,
    ) -> Result<String> {
        flex::download_from(
            &self.client.web.config().flex_url,
            token,
            query_id,
            period,
            10,
            Duration::from_secs(5),
        )
        .await
    }
}

impl Market<'_> {
    /// A regulatory snapshot of `conid` (`GET /v1/api/md/regsnapshot`): the
    /// NBBO quote, for USD 0.01 each. Not in either OpenAPI document; IBKR
    /// documents it in its Web API guide.
    pub async fn regulatory_snapshot(&self, conid: i64) -> Result<Value> {
        let query = [("conid".to_string(), conid.to_string())];
        let answer = self
            .client
            .web
            .exchange(
                Route::Session,
                Method::GET,
                "md/regsnapshot",
                &query,
                Body::Empty,
            )
            .await?;
        Ok(json_or_text(&answer.body))
    }
}

impl Scanner<'_> {
    /// Parameters of the HMDS scanner (`GET /v1/api/hmds/scanner/params`).
    /// Not in either OpenAPI document.
    #[deprecated(
        note = "In neither spec; the parameters of the HMDS scanner. Use Scanner::params."
    )]
    pub async fn hmds_params(&self) -> Result<Value> {
        let answer = self
            .client
            .web
            .exchange(
                Route::Session,
                Method::GET,
                "hmds/scanner/params",
                &[],
                Body::Empty,
            )
            .await?;
        Ok(json_or_text(&answer.body))
    }
}
