//! Client for the Interactive Brokers Web API (formerly Client Portal API).
//!
//! [`Client`] is the typed API: every operation of IBKR's Web API, grouped
//! in namespaces such as `client.orders()` and `client.portfolio()`, with
//! typed requests and answers ([`api`]). Under it are the request core
//! ([`WebClient`]: base URL, authentication and rate limits), WebSocket streaming
//! ([`ws::WsClient`]), OAuth 1.0a request signing ([`oauth`]), OAuth 2.0
//! ([`oauth2`]) and the Flex Web Service ([`flex`]).

pub mod api;
pub mod client;
pub mod flex;
pub mod oauth;
pub mod oauth2;
pub mod ws;

pub use api::{Client, Document};
pub use client::{GATEWAY_URL, OAUTH_URL, WebClient, WebConfig, WebError};
pub use oauth::OAuthConfig;
pub use oauth2::OAuth2Config;
pub use ws::{WsAuth, WsClient, WsMessage, WsSender};
