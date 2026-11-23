//! Connection options and requests about the connection itself.

use super::{Client, Connect};
use crate::ib::{Error, Result};
use chrono::{DateTime, Utc};
use ibkit_tws::server_versions as sv;
use ibkit_tws::{Verification, VerifyAnswer, VerifyChallenge};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// How much TWS writes to its API log (TWS's `setServerLogLevel`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LogLevel {
    System,
    #[default]
    Error,
    Warning,
    Information,
    Detail,
}

impl LogLevel {
    fn as_tws(self) -> i32 {
        match self {
            Self::System => 1,
            Self::Error => 2,
            Self::Warning => 3,
            Self::Information => 4,
            Self::Detail => 5,
        }
    }
}

/// The login's user information.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserInfo {
    /// The white branding id of the login; `None` for an IB login.
    pub white_branding_id: Option<String>,
}

impl Connect {
    /// Extra options of the API handshake, for example `"+PACEAPI"`
    /// (TWS paces requests instead of refusing them over the rate limit).
    pub fn connect_options(mut self, options: &str) -> Self {
        self.opts.connect.connect_options = options.into();
        self
    }

    /// The optional capabilities sent with the API start (TWS's
    /// `optionalCapabilities`).
    pub fn optional_capabilities(mut self, capabilities: &str) -> Self {
        self.opts.connect.optional_capabilities = capabilities.into();
        self
    }

    /// Verify this application as a registered IB API vendor while
    /// connecting, before the API starts: ibkit sends `api_name` and
    /// `api_version`, `sign` answers TWS's challenge, and the connect fails
    /// when `sign` returns an error (with its message) or TWS refuses the
    /// answer.
    ///
    /// With `opaque_isv_key`, ibkit uses IB's verify-and-auth exchange: the
    /// challenge then has an `xyz_challenge`, and the answer needs an
    /// `xyz_response`.
    pub fn verify(
        mut self,
        api_name: &str,
        api_version: &str,
        opaque_isv_key: Option<&str>,
        sign: impl Fn(&VerifyChallenge) -> std::result::Result<VerifyAnswer, String>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.opts.connect.verification = Some(Verification {
            api_name: api_name.into(),
            api_version: api_version.into(),
            opaque_isv_key: opaque_isv_key.map(Into::into),
            sign: Arc::new(sign),
        });
        self
    }
}

impl Client {
    /// The time of the TWS or IB Gateway host, to the millisecond from
    /// server version 197, else to the second.
    pub async fn server_time(&self) -> Result<DateTime<Utc>> {
        let time = if self.server_version() >= sv::CURRENT_TIME_IN_MILLIS {
            let ms = self.ib.req_current_time_in_millis().await?;
            DateTime::from_timestamp_millis(ms).ok_or(ms)
        } else {
            let s = self.ib.req_current_time().await?;
            DateTime::from_timestamp(s, 0).ok_or(s)
        };
        time.map_err(|t| {
            Error::Invalid(format!(
                "TWS sent the server time {t}, which is out of range; check the clock of the TWS host"
            ))
        })
    }

    /// How much TWS writes to its API log from now on.
    pub fn set_log_level(&self, level: LogLevel) -> Result<()> {
        Ok(self.ib.client().set_server_log_level(level.as_tws())?)
    }

    /// Information about the login (server version 167 or newer).
    pub async fn user_info(&self) -> Result<UserInfo> {
        let id = self.ib.req_user_info().await?;
        Ok(UserInfo {
            white_branding_id: (!id.is_empty()).then_some(id),
        })
    }
}
