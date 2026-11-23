//! REST client for the IBKR Web API (Client Portal API).
//!
//! Two session modes exist:
//!
//! * **Gateway**: the Client Portal Gateway runs locally (default
//!   `https://localhost:5000/v1/api`) and holds a browser login session. It
//!   uses a self-signed certificate, so certificate checks are off by default
//!   for `localhost`.
//! * **OAuth 1.0a**: requests go to `https://api.ibkr.com/v1/api` and every
//!   request is signed; start the session with `Auth::oauth1_init` of
//!   [`crate::Client`] first.
//! * **OAuth 2.0**: requests go to `https://api.ibkr.com/v1/api` with a bearer
//!   token; start the session with `Auth::oauth2_init` first.
//!
//! [`WebClient`] is the request core under [`crate::Client`]: base URL,
//! authentication, cookies and rate limits.

use crate::oauth::{self, OAuthConfig, Signing};
use crate::oauth2::{self, OAuth2Config};
pub use reqwest::Method;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::Duration;

/// Default base URL of the local Client Portal Gateway.
pub const GATEWAY_URL: &str = "https://localhost:5000/v1/api";
/// Base URL for OAuth sessions.
pub const OAUTH_URL: &str = "https://api.ibkr.com/v1/api";

/// Errors of the Web API client.
#[derive(Debug, thiserror::Error)]
pub enum WebError {
    #[error("HTTP request to {url} failed: {source}")]
    Http { url: String, source: reqwest::Error },
    #[error("{method} {url} returned HTTP {status}: {body}")]
    Status {
        method: String,
        url: String,
        status: u16,
        body: String,
    },
    #[error(transparent)]
    OAuth(#[from] oauth::OAuthError),
    #[error(transparent)]
    WebSocket(#[from] crate::ws::WsError),
    #[error(
        "{method} {url} answered with JSON that does not match {type_name}: {source}. The answer was: {body}. Send the raw request (the client's request method) for the JSON as it is, and report the mismatch to ibkit."
    )]
    Decode {
        method: String,
        url: String,
        type_name: &'static str,
        source: serde_json::Error,
        body: String,
    },
    #[error("IBKR did not accept the order: {0}")]
    Order(String),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, WebError>;

impl WebError {
    pub fn kind(&self) -> ibkit_tws::ErrorKind {
        match self {
            Self::Http { .. } => ibkit_tws::ErrorKind::Connection,
            Self::Invalid(_) => ibkit_tws::ErrorKind::InvalidArgument,
            Self::WebSocket(e) => e.kind(),
            Self::Order(_) => ibkit_tws::ErrorKind::Request,
            Self::Status { .. } | Self::OAuth(_) | Self::Decode { .. } => {
                ibkit_tws::ErrorKind::Other
            }
        }
    }
}

/// One of the HTTP methods that the Web API uses, from its name in any case.
pub fn parse_method(name: &str) -> Result<Method> {
    match name.to_ascii_uppercase().as_str() {
        "GET" => Ok(Method::GET),
        "POST" => Ok(Method::POST),
        "PUT" => Ok(Method::PUT),
        "PATCH" => Ok(Method::PATCH),
        "DELETE" => Ok(Method::DELETE),
        _ => Err(WebError::Invalid(format!(
            "You gave the HTTP method {name:?}. Use GET, POST, PUT, PATCH or DELETE."
        ))),
    }
}

/// Settings of a [`WebClient`].
#[derive(Clone, Debug)]
pub struct WebConfig {
    pub base_url: String,
    /// Accept self-signed certificates (the local gateway uses one).
    pub accept_invalid_certs: bool,
    pub timeout: Duration,
    pub oauth: Option<OAuthConfig>,
    pub oauth2: Option<OAuth2Config>,
    /// Wait before a request that would exceed IBKR's rate limits (10
    /// requests per second per session, and the per-endpoint limits).
    /// IBKR answers excess requests with 429 and blocks the IP address for
    /// 10 to 15 minutes.
    pub pacing: bool,
    /// Base URL of the Flex Web Service (default [`crate::flex::FLEX_URL`]);
    /// tests point it at a local server.
    pub flex_url: String,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            base_url: GATEWAY_URL.into(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(30),
            oauth: None,
            oauth2: None,
            pacing: true,
            flex_url: crate::flex::FLEX_URL.into(),
        }
    }
}

/// Sliding-window request pacing with IBKR's documented Web API limits
/// (Trading, "Pacing Limitations").
#[derive(Debug, Default)]
pub(crate) struct Pacer {
    sent: std::collections::HashMap<String, std::collections::VecDeque<std::time::Instant>>,
}

/// `(window key, max requests, period)` rules that apply to `method path`.
fn pacing_rules(method: &str, path: &str) -> Vec<(String, usize, Duration)> {
    const SEC: Duration = Duration::from_secs(1);
    let path = path.trim_start_matches('/').split('?').next().unwrap_or("");
    let mut rules = vec![("*".to_string(), 10, SEC)];
    let endpoint = |max, period| (format!("{method} {path}"), max, period);
    match (method, path) {
        (
            "GET",
            "iserver/account/orders"
            | "iserver/account/trades"
            | "iserver/account/pnl/partitioned"
            | "portfolio/accounts"
            | "portfolio/subaccounts",
        ) => rules.push(endpoint(1, Duration::from_secs(5))),
        ("GET", "iserver/marketdata/history") => rules.push(endpoint(50, Duration::from_secs(60))),
        ("GET", "iserver/scanner/params")
        | ("POST", "pa/performance" | "pa/summary" | "pa/transactions") => {
            rules.push(endpoint(1, Duration::from_secs(900)))
        }
        ("POST", "iserver/scanner/run") | (_, "tickle") => rules.push(endpoint(1, SEC)),
        ("GET", "sso/validate") => rules.push(endpoint(1, Duration::from_secs(60))),
        (_, p) if p.starts_with("fyi/") => {
            // One request per second per FYI endpoint; ids in the path
            // (typecodes, notification and device ids) share the endpoint.
            let mut parts = p.split('/');
            let group = parts.nth(1).unwrap_or("");
            let next = parts.next().unwrap_or("");
            let fixed = matches!(next, "" | "more" | "email" | "device");
            let key = if fixed {
                format!("{method} fyi/{group}/{next}")
            } else {
                format!("{method} fyi/{group}/{{id}}")
            };
            rules.push((key, 1, SEC));
        }
        _ => {}
    }
    rules
}

impl Pacer {
    /// Reserve a slot for `method path` at or after `now`; returns how long
    /// to wait before sending.
    pub(crate) fn reserve(
        &mut self,
        method: &str,
        path: &str,
        now: std::time::Instant,
    ) -> Duration {
        let rules = pacing_rules(method, path);
        let mut at = now;
        for (key, max, period) in &rules {
            let sent = self.sent.entry(key.clone()).or_default();
            while sent.front().is_some_and(|t| *t + *period <= at) {
                sent.pop_front();
            }
            if sent.len() >= *max {
                at = at.max(sent[sent.len() - max] + *period);
            }
        }
        for (key, _, period) in &rules {
            let sent = self.sent.entry(key.clone()).or_default();
            // Reservations can lie in the future; keep the window sorted.
            let pos = sent.partition_point(|t| *t <= at);
            sent.insert(pos, at);
            while sent.front().is_some_and(|t| *t + *period <= now) {
                sent.pop_front();
            }
        }
        at - now
    }
}

impl WebConfig {
    pub fn oauth(cfg: OAuthConfig) -> Self {
        Self {
            base_url: OAUTH_URL.into(),
            accept_invalid_certs: false,
            oauth: Some(cfg),
            ..Default::default()
        }
    }

    pub fn oauth2(cfg: OAuth2Config) -> Self {
        Self {
            base_url: OAUTH_URL.into(),
            accept_invalid_certs: false,
            oauth2: Some(cfg),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Default)]
struct LiveSession {
    token: String,
    expires_ms: i64,
}

/// Web API client.
pub struct WebClient {
    pub(crate) http: reqwest::Client,
    cfg: WebConfig,
    session: Mutex<LiveSession>,
    /// OAuth 2.0 access token for `/gw/api` requests.
    access: Mutex<LiveSession>,
    pacer: Mutex<Pacer>,
}

/// A 2xx answer.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub method: String,
    pub url: String,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// Host and authentication of one request.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Route<'a> {
    /// `/v1/api` on [`WebConfig::base_url`] with the session authentication
    /// and the rate limits.
    Session,
    /// `/gw/api` on [`OAuth2Config::auth_url`] with the OAuth 2.0 access
    /// token; a body is a signed JWT.
    Gw,
    /// Pre-trade compliance: a JWT with the `accountId` claim of
    /// `master_account` is the bearer token, and a body is a signed JWT sent
    /// as `text/plain`.
    Compliance { master_account: &'a str },
}

/// Body of one request.
#[derive(Clone, Debug)]
pub(crate) enum Body {
    Empty,
    Json(Value),
    Form(Vec<(String, String)>),
}

/// Send `req`: the 2xx answer, otherwise [`WebError::Status`] with the body
/// as text.
pub(crate) async fn fetch(method: &str, url: &str, req: reqwest::RequestBuilder) -> Result<Answer> {
    let http_err = |source| WebError::Http {
        url: url.into(),
        source,
    };
    let resp = req.send().await.map_err(http_err)?;
    let status = resp.status();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let body = resp.bytes().await.map_err(http_err)?.to_vec();
    if !status.is_success() {
        return Err(WebError::Status {
            method: method.into(),
            url: url.into(),
            status: status.as_u16(),
            body: String::from_utf8_lossy(&body).into_owned(),
        });
    }
    Ok(Answer {
        method: method.into(),
        url: url.into(),
        content_type,
        body,
    })
}

/// The body as JSON: an empty body is `Null`, a body that is not JSON a
/// `String`.
pub(crate) fn json_or_text(body: &[u8]) -> Value {
    let text = String::from_utf8_lossy(body);
    if text.trim().is_empty() {
        return Value::Null;
    }
    serde_json::from_str(&text).unwrap_or_else(|_| Value::String(text.into_owned()))
}

/// `base` and `path` with one slash between them.
pub(crate) fn join(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl WebClient {
    pub fn new(cfg: WebConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .cookie_store(true)
            .danger_accept_invalid_certs(cfg.accept_invalid_certs)
            .timeout(cfg.timeout)
            .user_agent("ibkit")
            .build()
            .map_err(|e| WebError::Http {
                url: cfg.base_url.clone(),
                source: e,
            })?;
        Ok(Self {
            http,
            cfg,
            session: Mutex::new(LiveSession::default()),
            access: Mutex::new(LiveSession::default()),
            pacer: Mutex::new(Pacer::default()),
        })
    }

    /// Client for the local gateway at `base_url` (for example `GATEWAY_URL`).
    pub fn gateway(base_url: &str) -> Result<Self> {
        Self::new(WebConfig {
            base_url: base_url.into(),
            ..Default::default()
        })
    }

    pub fn base_url(&self) -> &str {
        &self.cfg.base_url
    }

    pub(crate) fn config(&self) -> &WebConfig {
        &self.cfg
    }

    /// Current OAuth 1.0a live session token or OAuth 2.0 bearer token, if one
    /// was obtained and has not expired.
    pub fn live_session_token(&self) -> Option<String> {
        let s = self.session.lock().expect("session lock");
        let expired = s.expires_ms > 0 && s.expires_ms <= unix_now() * 1000;
        (!s.token.is_empty() && !expired).then(|| s.token.clone())
    }

    /// Expiry of that token in milliseconds since the epoch.
    pub fn live_session_token_expiration(&self) -> i64 {
        self.session.lock().expect("session lock").expires_ms
    }

    fn url(&self, path: &str) -> String {
        join(&self.cfg.base_url, path)
    }

    /// Derive the OAuth 1.0a live session token with Diffie-Hellman and keep
    /// it for the following requests.
    pub(crate) async fn oauth_live_session_token(&self) -> Result<()> {
        let cfg = self.cfg.oauth.clone().ok_or_else(|| {
            WebError::Invalid("the OAuth 1.0a session start needs OAuth 1.0a credentials, but the client has none; create the client with an OAuth 1.0a config (consumer key, access token, secrets, keys and DH prime)".into())
        })?;
        let enc = oauth::read_private_key(&cfg.encryption_key_pem)?;
        let sig = oauth::read_private_key(&cfg.signature_key_pem)?;
        let prepend = oauth::live_session_token_prepend(&cfg.access_token_secret, &enc)?;
        let random = oauth::dh_random();
        let challenge = oauth::dh_challenge(&cfg.dh_prime, &random, cfg.dh_generator)?;
        let resp = self
            .rsa_post(
                &cfg,
                "oauth/live_session_token",
                ("diffie_hellman_challenge", challenge),
                &sig,
                &prepend,
            )
            .await?;
        let dh_response = resp["diffie_hellman_response"].as_str().unwrap_or_default();
        let token = oauth::live_session_token(&cfg.dh_prime, &random, dh_response, &prepend)?;
        let signature = resp["live_session_token_signature"]
            .as_str()
            .unwrap_or_default();
        if !oauth::validate_live_session_token(&token, signature, &cfg.consumer_key) {
            return Err(WebError::Invalid(
                "the live session token does not match the server signature; check the consumer key, access token secret and DH prime".into(),
            ));
        }
        *self.session.lock().expect("session lock") = LiveSession {
            token,
            expires_ms: resp["live_session_token_expiration"].as_i64().unwrap_or(0),
        };
        Ok(())
    }

    /// Third-party OAuth 1.0a, step 1: `POST oauth/request_token` signed with
    /// RSA-SHA256 by the signature key (`oauth_callback=oob`). Returns the
    /// temporary `oauth_token` the user authorizes at IBKR; the access token
    /// in [`OAuthConfig`] is not used.
    pub async fn oauth_request_token(&self) -> Result<String> {
        let mut cfg = self.cfg.oauth.clone().ok_or_else(|| {
            WebError::Invalid("the OAuth request token needs OAuth 1.0a credentials with the consumer key and signature key, but the client has none; create the client with an OAuth 1.0a config".into())
        })?;
        cfg.access_token.clear();
        let key = oauth::read_private_key(&cfg.signature_key_pem)?;
        let resp = self
            .rsa_post(
                &cfg,
                "oauth/request_token",
                ("oauth_callback", "oob".into()),
                &key,
                "",
            )
            .await?;
        resp["oauth_token"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| {
                WebError::Invalid(format!(
                    "POST oauth/request_token returned no oauth_token: {resp}; check the consumer key and that the signature key is the one registered for it"
                ))
            })
    }

    /// Third-party OAuth 1.0a, step 3: exchange the authorized
    /// `request_token` and the `verifier` IBKR showed the user for a
    /// permanent access token. Returns `oauth_token`, `oauth_token_secret`
    /// and `is_true` (whether the user is a paper account).
    pub async fn oauth_access_token(&self, request_token: &str, verifier: &str) -> Result<Value> {
        let mut cfg = self.cfg.oauth.clone().ok_or_else(|| {
            WebError::Invalid(
                "the OAuth access token needs OAuth 1.0a credentials with the consumer key and signature key, but the client has none; create the client with an OAuth 1.0a config"
                    .into(),
            )
        })?;
        cfg.access_token = request_token.into();
        let key = oauth::read_private_key(&cfg.signature_key_pem)?;
        self.rsa_post(
            &cfg,
            "oauth/access_token",
            ("oauth_verifier", verifier.into()),
            &key,
            "",
        )
        .await
    }

    /// POST to an OAuth 1.0a token endpoint, signed with RSA-SHA256.
    async fn rsa_post(
        &self,
        cfg: &OAuthConfig,
        path: &str,
        extra: (&str, String),
        key: &rsa::RsaPrivateKey,
        prepend: &str,
    ) -> Result<Value> {
        let url = self.url(path);
        let auth = oauth::sign_request(
            cfg,
            "POST",
            &url,
            &[],
            &[extra],
            Signing::Rsa { key, prepend },
        )?;
        let req = self
            .http
            .post(&url)
            .header("Authorization", auth)
            .header("Content-Length", "0");
        self.send("POST", &url, req).await
    }

    /// Create the OAuth 2.0 SSO session and keep its bearer token for the
    /// following requests.
    pub(crate) async fn oauth2_bearer_token(&self) -> Result<()> {
        let cfg = self.oauth2_config()?;
        let session = self
            .gw_request(
                Method::POST,
                "gw/api/v1/sso-sessions",
                &[],
                Some(&json!({"ip": cfg.ip, "credential": cfg.credential})),
            )
            .await?;
        let bearer = session["access_token"].as_str().unwrap_or_default();
        if bearer.is_empty() {
            return Err(WebError::Invalid(format!(
                "POST gw/api/v1/sso-sessions returned no access_token: {session}; check the username (credential) and that ip is the public address this request comes from"
            )));
        }
        *self.session.lock().expect("session lock") = LiveSession {
            token: bearer.into(),
            expires_ms: (unix_now() + 86400) * 1000,
        };
        Ok(())
    }

    pub(crate) fn oauth2_config(&self) -> Result<&OAuth2Config> {
        self.cfg.oauth2.as_ref().ok_or_else(|| {
            WebError::Invalid(
                "this request needs OAuth 2.0 credentials, but the client has none; create the client with an OAuth 2.0 config (client id, key id, credential, private key and IP)".into(),
            )
        })
    }

    /// OAuth 2.0 access token (`POST {auth_url}/oauth2/api/v1/token` with a
    /// signed client assertion) for the scopes in [`OAuth2Config::scope`];
    /// kept until shortly before it expires.
    pub async fn oauth2_access_token(&self) -> Result<String> {
        let now = unix_now();
        {
            let a = self.access.lock().expect("access token lock");
            if !a.token.is_empty() && a.expires_ms > (now + 5) * 1000 {
                return Ok(a.token.clone());
            }
        }
        let cfg = self.oauth2_config()?;
        let key = cfg.private_key()?;
        let url = join(&cfg.auth_url, "oauth2/api/v1/token");
        let assertion = oauth2::access_token_assertion(cfg, &key, now);
        let req = self
            .http
            .post(&url)
            .form(&oauth2::token_form(cfg, &assertion));
        let answer = self.send("POST", &url, req).await?;
        let token = answer["access_token"].as_str().unwrap_or_default();
        if token.is_empty() {
            return Err(WebError::Invalid(format!(
                "POST {url} returned no access_token: {answer}; check the client id, key id, scope and that the private key matches the registered public key"
            )));
        }
        *self.access.lock().expect("access token lock") = LiveSession {
            token: token.into(),
            expires_ms: (now + answer["expires_in"].as_i64().unwrap_or(60)) * 1000,
        };
        Ok(token.into())
    }

    /// Send one request to a `/gw/api` path (Account Management, third-party,
    /// echo and SSO endpoints) on [`OAuth2Config::auth_url`] with the OAuth
    /// 2.0 access token. A body is sent as a signed JWT (`application/jwt`,
    /// valid 60 s; 24 h for `sso-sessions` as IBKR documents), as the "Signed
    /// JWT" security policy requires for every POST and PATCH there.
    pub async fn gw_request(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&Value>,
    ) -> Result<Value> {
        let body = body.map_or(Body::Empty, |b| Body::Json(b.clone()));
        let answer = self.exchange(Route::Gw, method, path, query, body).await?;
        Ok(json_or_text(&answer.body))
    }

    /// Send one request on `route` to `path` (relative to the route's host).
    pub(crate) async fn exchange(
        &self,
        route: Route<'_>,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Body,
    ) -> Result<Answer> {
        let (url, req) = match route {
            Route::Session => {
                let url = self.url(path);
                // Wait first: an OAuth 1.0a signature carries a timestamp and a nonce.
                if self.cfg.pacing {
                    let wait = self.pacer.lock().expect("pacer lock").reserve(
                        method.as_str(),
                        path,
                        std::time::Instant::now(),
                    );
                    if !wait.is_zero() {
                        tracing::debug!(?wait, path, "waiting for IBKR's Web API rate limit");
                        tokio::time::sleep(wait).await;
                    }
                }
                let mut req = self.http.request(method.clone(), &url).query(query);
                match (&self.cfg.oauth, &self.cfg.oauth2) {
                    (_, Some(_)) => {
                        let token = self.live_session_token().ok_or_else(|| {
                            WebError::Invalid("the request came without a current OAuth 2.0 bearer token; start the OAuth 2.0 session (oauth2 init) first, and again after the token expires (see the live session token expiration)".into())
                        })?;
                        req = req.bearer_auth(token);
                    }
                    (Some(cfg), None) => {
                        let token = self.live_session_token().ok_or_else(|| {
                            WebError::Invalid("the request came without a current OAuth 1.0a live session token; start the OAuth 1.0a session (oauth1 init) first, and again after the token expires (see the live session token expiration)".into())
                        })?;
                        // A form body is part of the OAuth 1.0a signature base string.
                        let mut signed = query.to_vec();
                        if let Body::Form(form) = &body {
                            signed.extend(form.iter().cloned());
                        }
                        let auth = oauth::sign_request(
                            cfg,
                            method.as_str(),
                            &url,
                            &signed,
                            &[],
                            Signing::Hmac {
                                live_session_token: &token,
                            },
                        )?;
                        req = req.header("Authorization", auth);
                    }
                    (None, None) => {}
                }
                let req = match body {
                    Body::Json(b) => req.json(&b),
                    Body::Form(f) => req.form(&f),
                    Body::Empty if method == Method::POST => req.header("Content-Length", "0"),
                    Body::Empty => req,
                };
                (url, req)
            }
            Route::Gw => {
                let token = self.oauth2_access_token().await?;
                let cfg = self.oauth2_config()?;
                let url = join(&cfg.auth_url, path);
                let req = self
                    .http
                    .request(method.clone(), &url)
                    .query(query)
                    .bearer_auth(token);
                if method == Method::GET || method == Method::DELETE {
                    (url, req)
                } else {
                    let lifetime = if path.ends_with("sso-sessions") {
                        86400
                    } else {
                        60
                    };
                    let claims = match body {
                        Body::Json(b) => b,
                        Body::Empty => Value::Null,
                        Body::Form(_) => {
                            return Err(WebError::Invalid(format!(
                                "{method} {path} got a form body; /gw/api requests take a JSON object, which ibkit signs as a JWT"
                            )));
                        }
                    };
                    let jwt = oauth2::signed_body(
                        cfg,
                        &cfg.private_key()?,
                        &claims,
                        unix_now(),
                        lifetime,
                    )?;
                    (url, req.header("Content-Type", "application/jwt").body(jwt))
                }
            }
            Route::Compliance { master_account } => {
                let cfg = self.oauth2_config()?;
                let key = cfg.private_key()?;
                let now = unix_now();
                let bearer =
                    oauth2::signed_body(cfg, &key, &json!({"accountId": master_account}), now, 60)?;
                let url = join(&cfg.auth_url, path);
                let req = self
                    .http
                    .request(method.clone(), &url)
                    .query(query)
                    .bearer_auth(bearer);
                let req = match body {
                    Body::Json(b) => req
                        .header("Content-Type", "text/plain")
                        .body(oauth2::signed_body(cfg, &key, &b, now, 60)?),
                    Body::Empty => req,
                    Body::Form(_) => {
                        return Err(WebError::Invalid(format!(
                            "{method} {path} got a form body; pre-trade compliance requests take a JSON object, which ibkit signs as a JWT"
                        )));
                    }
                };
                (url, req)
            }
        };
        fetch(method.as_str(), &url, req).await
    }

    /// Send `req` and parse the answer as JSON (an empty body is `Null`,
    /// a body that is not JSON a `String`).
    pub(crate) async fn send(
        &self,
        method: &str,
        url: &str,
        req: reqwest::RequestBuilder,
    ) -> Result<Value> {
        Ok(json_or_text(&fetch(method, url, req).await?.body))
    }

    /// Send one request to `path` (relative to the base URL).
    pub async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&Value>,
    ) -> Result<Value> {
        let body = body.map_or(Body::Empty, |b| Body::Json(b.clone()));
        let answer = self
            .exchange(Route::Session, method, path, query, body)
            .await?;
        Ok(json_or_text(&answer.body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn pacer_follows_ibkrs_rate_limits() {
        let mut p = Pacer::default();
        let t0 = Instant::now();
        // Ten requests per second overall; the eleventh waits.
        for _ in 0..10 {
            assert_eq!(p.reserve("GET", "iserver/accounts", t0), Duration::ZERO);
        }
        assert_eq!(
            p.reserve("GET", "iserver/accounts", t0),
            Duration::from_secs(1)
        );
        // One request per 5 s on GET iserver/account/orders.
        let mut p = Pacer::default();
        assert_eq!(
            p.reserve("GET", "/iserver/account/orders", t0),
            Duration::ZERO
        );
        assert_eq!(
            p.reserve("GET", "iserver/account/orders?force=true", t0),
            Duration::from_secs(5)
        );
        assert_eq!(p.reserve("GET", "iserver/accounts", t0), Duration::ZERO);
        // FYI endpoints with ids share one limit; different endpoints do not.
        let mut p = Pacer::default();
        assert_eq!(p.reserve("PUT", "fyi/notifications/1", t0), Duration::ZERO);
        assert_eq!(
            p.reserve("PUT", "fyi/notifications/2", t0),
            Duration::from_secs(1)
        );
        assert_eq!(
            p.reserve("GET", "fyi/notifications/more", t0),
            Duration::ZERO
        );
        // Once the window passes, no wait.
        let mut p = Pacer::default();
        assert_eq!(p.reserve("POST", "iserver/scanner/run", t0), Duration::ZERO);
        let later = t0 + Duration::from_secs(1);
        assert_eq!(
            p.reserve("POST", "iserver/scanner/run", later),
            Duration::ZERO
        );
    }
}
