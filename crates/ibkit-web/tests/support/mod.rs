//! A local HTTP server that records requests, and clients pointed at it.

#![allow(dead_code)]

use base64::Engine;
use ibkit_web::{Client, OAuth2Config, WebConfig};
use serde_json::Value;
use std::sync::OnceLock;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::UnboundedReceiver;

/// One request as the server received it.
#[derive(Debug)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The body as JSON: a JWT body (`application/jwt`, `text/plain`) as its
    /// claims without `iss`, `iat` and `exp`, a form as an object of
    /// strings, and an empty body as `null`.
    pub fn json(&self) -> Value {
        let ctype = self.header("content-type").unwrap_or_default();
        let text = String::from_utf8_lossy(&self.body).into_owned();
        if text.is_empty() {
            return Value::Null;
        }
        if ctype.starts_with("application/jwt") || ctype.starts_with("text/plain") {
            let mut claims = jwt_claims(&text);
            for key in ["iss", "iat", "exp"] {
                claims
                    .as_object_mut()
                    .expect("JWT claims object")
                    .remove(key);
            }
            return claims;
        }
        if ctype.starts_with("application/x-www-form-urlencoded") {
            return strings(decode_pairs(&text));
        }
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("body is not JSON ({e}): {text}"))
    }
}

pub fn jwt_claims(jwt: &str) -> Value {
    let part = jwt.split('.').nth(1).expect("a JWT has three parts");
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(part)
        .expect("JWT claims are base64url");
    serde_json::from_slice(&bytes).expect("JWT claims are JSON")
}

fn unhex(s: &str) -> String {
    let s = s.replace('+', " ");
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).expect("percent escape"));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).expect("UTF-8 after percent decoding")
}

pub fn decode_pairs(text: &str) -> Vec<(String, String)> {
    text.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (unhex(k), unhex(v))
        })
        .collect()
}

/// An object of string values from pairs (an expected form body).
pub fn strings<K: Into<String>>(pairs: Vec<(K, String)>) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .map(|(k, v)| (k.into(), Value::String(v)))
            .collect(),
    )
}

/// An object from key-value pairs (an expected JSON body).
pub fn object(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// The form fields that a struct serializes to (an expected form body).
pub fn form_of(v: &Value) -> Value {
    let Value::Object(fields) = v else {
        return Value::Null;
    };
    if fields.values().all(Value::is_null) {
        return Value::Null;
    }
    Value::Object(
        fields
            .iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| {
                let text = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                (k.clone(), Value::String(text))
            })
            .collect(),
    )
}

/// HTTP server answering every request with the JSON `reply`; returns the
/// root URL (`http://127.0.0.1:port`) and the requests it receives.
pub async fn server(reply: &'static str) -> (String, UnboundedReceiver<Seen>) {
    server_seq(vec![("application/json", reply)]).await
}

/// HTTP server answering the n-th request with `replies[n]` (content type
/// and body; the last one repeats).
pub async fn server_seq(
    replies: Vec<(&'static str, &'static str)>,
) -> (String, UnboundedReceiver<Seen>) {
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let tx = tx.clone();
            let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let (ctype, reply) = replies[n.min(replies.len() - 1)];
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = vec![0u8; 65536];
                let (head_len, body_len) = loop {
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&raw[..end]).to_lowercase();
                        let len = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length: "))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if raw.len() >= end + 4 + len || n == 0 {
                            break (end, len);
                        }
                    } else if n == 0 {
                        return;
                    }
                };
                let head = String::from_utf8_lossy(&raw[..head_len]).into_owned();
                let mut lines = head.split("\r\n");
                let mut start = lines.next().unwrap_or_default().split(' ');
                let method = start.next().unwrap_or_default().to_string();
                let target = start.next().unwrap_or_default().to_string();
                let (path, query) = target.split_once('?').unwrap_or((&target, ""));
                let headers = lines
                    .filter_map(|l| l.split_once(": "))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                let body_start = head_len + 4;
                let body = raw[body_start..(body_start + body_len).min(raw.len())].to_vec();
                let _ = tx.send(Seen {
                    method,
                    path: path.to_string(),
                    query: decode_pairs(query),
                    headers,
                    body,
                });
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    (root, rx)
}

/// A gateway client (no authentication, no rate limits) on a new server.
pub async fn session() -> (Client, UnboundedReceiver<Seen>) {
    let (root, rx) = server("{}").await;
    (gateway(&root), rx)
}

/// A gateway client without rate limits for the server at `root`.
pub fn gateway(root: &str) -> Client {
    let cfg = WebConfig {
        base_url: format!("{root}/v1/api"),
        pacing: false,
        ..Default::default()
    };
    Client::new(cfg).unwrap()
}

/// A PEM key made once per test binary; RSA key generation is slow.
pub fn private_key_pem() -> &'static str {
    static PEM: OnceLock<String> = OnceLock::new();
    PEM.get_or_init(|| {
        use rsa::pkcs1::EncodeRsaPrivateKey;
        let key = rsa::RsaPrivateKey::new(&mut rand::thread_rng(), 1024).unwrap();
        key.to_pkcs1_pem(rsa::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string()
    })
}

/// An OAuth 2.0 client whose token, `/gw/api` and compliance requests go
/// to a new server; every answer is an access token.
pub async fn oauth2() -> (Client, UnboundedReceiver<Seen>) {
    let (root, rx) = server(r#"{"access_token":"acc-1","expires_in":600}"#).await;
    let mut cfg = OAuth2Config::new("client", "kid", "user1", private_key_pem(), "1.2.3.4");
    cfg.auth_url = root.clone();
    let cfg = WebConfig {
        base_url: format!("{root}/v1/api"),
        pacing: false,
        ..WebConfig::oauth2(cfg)
    };
    (Client::new(cfg).unwrap(), rx)
}

/// The next request that is not an OAuth 2.0 token request.
pub async fn next(seen: &mut UnboundedReceiver<Seen>) -> Seen {
    loop {
        let req = tokio::time::timeout(std::time::Duration::from_secs(5), seen.recv())
            .await
            .expect("the client sent a request within 5 s")
            .expect("the server is running");
        if req.path != "/oauth2/api/v1/token" {
            return req;
        }
    }
}

/// Check the next request: method, path, query (in any order) and body.
pub async fn expect(
    seen: &mut UnboundedReceiver<Seen>,
    method: &str,
    path: String,
    query: Vec<(&str, String)>,
    body: Value,
) {
    let req = next(seen).await;
    assert_eq!(req.method, method, "method of {path}");
    assert_eq!(req.path, path, "path");
    let mut got = req.query.clone();
    let mut want: Vec<(String, String)> =
        query.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    got.sort();
    want.sort();
    assert_eq!(got, want, "query of {method} {path}");
    assert_eq!(req.json(), body, "body of {method} {path}");
}
