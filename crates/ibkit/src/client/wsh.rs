//! Wall Street Horizon corporate event data; see [`Client::wsh`].

use super::Client;
use crate::ib::{Error, IB, Result};
use crate::state::{Collected, ReqKey};
use chrono::NaiveDate;
use ibkit_tws::Incoming;
use ibkit_tws::consts::UNSET_INTEGER;
use ibkit_tws::encode::Unsupported;
use ibkit_tws::server_versions as sv;
use ibkit_tws::types::WshEventData;
use serde::{Deserialize, Serialize};

impl Client {
    /// Wall Street Horizon (WSH) corporate events: earnings dates,
    /// dividends, conferences, ... It needs a WSH subscription.
    pub fn wsh(&self) -> Wsh<'_> {
        Wsh { ib: &self.ib }
    }
}

/// Which events [`Wsh::events`] returns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum WshEvents {
    /// The events of one contract.
    Contract { con_id: i32 },
    /// The events that a WSH filter selects, such as
    /// `{"watchlist": ["8314"]}`; [`Wsh::meta`] describes the filters.
    Filter { json: serde_json::Value },
}

/// A request for WSH events; build it with [`WshFilter::contract`] or
/// [`WshFilter::filter`], then set the other fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WshFilter {
    pub events: WshEvents,
    /// Add the events of the contracts on the TWS watchlists.
    #[serde(default)]
    pub fill_watchlist: bool,
    /// Add the events of the contracts in the portfolio.
    #[serde(default)]
    pub fill_portfolio: bool,
    /// Add the events of the competitors of the contracts.
    #[serde(default)]
    pub fill_competitors: bool,
    /// The first day of events.
    #[serde(default)]
    pub start: Option<NaiveDate>,
    /// The last day of events.
    #[serde(default)]
    pub end: Option<NaiveDate>,
    /// The maximum number of events.
    #[serde(default)]
    pub limit: Option<i32>,
}

impl WshFilter {
    /// The events of the contract `con_id`.
    pub fn contract(con_id: i32) -> Self {
        Self::of(WshEvents::Contract { con_id })
    }

    /// The events that the WSH filter `json` selects.
    pub fn filter(json: serde_json::Value) -> Self {
        Self::of(WshEvents::Filter { json })
    }

    fn of(events: WshEvents) -> Self {
        Self {
            events,
            fill_watchlist: false,
            fill_portfolio: false,
            fill_competitors: false,
            start: None,
            end: None,
            limit: None,
        }
    }
}

/// Wall Street Horizon data; see [`Client::wsh`].
#[derive(Clone, Copy, Debug)]
pub struct Wsh<'a> {
    ib: &'a IB,
}

impl Wsh<'_> {
    /// Fail as the official client does when the server is older than
    /// `min_version`, instead of sending a request that TWS reads wrong.
    fn require(&self, min_version: i32, feature: &'static str) -> Result<()> {
        let server_version = self.ib.client().server_version();
        if server_version < min_version {
            return Err(Error::Tws(
                Unsupported {
                    feature,
                    min_version,
                    server_version,
                }
                .into(),
            ));
        }
        Ok(())
    }

    /// Send one WSH request and return the JSON of its reply. TWS keeps a
    /// WSH request open until it is cancelled, so the cancel follows the
    /// reply.
    async fn fetch(
        &self,
        what: &'static str,
        send: impl FnOnce(&ibkit_tws::Client, i32) -> std::result::Result<(), ibkit_tws::Error>,
        cancel: fn(&ibkit_tws::Client, i32) -> std::result::Result<(), ibkit_tws::Error>,
    ) -> Result<serde_json::Value> {
        let req_id = self.ib.client().next_req_id();
        let reply = self
            .ib
            .request(what, ReqKey::Id(req_id), None, |c| send(c, req_id))
            .await;
        // After a TWS error the request is already closed.
        if !matches!(reply, Err(Error::Request(_)))
            && let Err(e) = cancel(self.ib.client(), req_id)
        {
            tracing::warn!(error = %e, "cancelling {what} failed");
        }
        let items = reply?;
        let json = items
            .into_iter()
            .find_map(|item| match item {
                Collected::Msg(
                    Incoming::WshMetaData { data_json, .. }
                    | Incoming::WshEventData { data_json, .. },
                ) => Some(data_json),
                _ => None,
            })
            .unwrap_or_default();
        serde_json::from_str(&json).map_err(|e| {
            Error::Invalid(format!(
                "TWS answered {what} with data that is not JSON ({e}): {json:.200}"
            ))
        })
    }

    /// The WSH metadata: the event types and the filter fields that
    /// [`Wsh::events`] takes, as IB's JSON.
    pub async fn meta(&self) -> Result<serde_json::Value> {
        self.require(sv::WSHE_CALENDAR, "Wall Street Horizon data")?;
        self.fetch(
            "reqWshMetaData",
            |c, req_id| c.req_wsh_meta_data(req_id),
            |c, req_id| c.cancel_wsh_meta_data(req_id),
        )
        .await
    }

    /// The events that `filter` selects, one JSON value per event.
    pub async fn events(&self, filter: &WshFilter) -> Result<Vec<serde_json::Value>> {
        self.require(sv::WSHE_CALENDAR, "Wall Street Horizon data")?;
        let (con_id, json) = match &filter.events {
            WshEvents::Contract { con_id } => (*con_id, String::new()),
            WshEvents::Filter { json } => (UNSET_INTEGER, json.to_string()),
        };
        if !json.is_empty()
            || filter.fill_watchlist
            || filter.fill_portfolio
            || filter.fill_competitors
        {
            self.require(
                sv::WSH_EVENT_DATA_FILTERS,
                "a WSH event filter (a filter, or filling from the watchlist, portfolio or competitors)",
            )?;
        }
        if filter.start.is_some() || filter.end.is_some() || filter.limit.is_some() {
            self.require(
                sv::WSH_EVENT_DATA_FILTERS_DATE,
                "WSH event dates or limit (start, end, limit)",
            )?;
        }
        let day = |d: Option<NaiveDate>| d.map(|d| d.format("%Y%m%d").to_string());
        let data = WshEventData {
            con_id,
            filter: json,
            fill_watchlist: filter.fill_watchlist,
            fill_portfolio: filter.fill_portfolio,
            fill_competitors: filter.fill_competitors,
            start_date: day(filter.start).unwrap_or_default(),
            end_date: day(filter.end).unwrap_or_default(),
            total_limit: filter.limit.unwrap_or(UNSET_INTEGER),
        };
        let value = self
            .fetch(
                "reqWshEventData",
                |c, req_id| c.req_wsh_event_data(req_id, &data),
                |c, req_id| c.cancel_wsh_event_data(req_id),
            )
            .await?;
        // The one reply holds every event of the request: a JSON array, or
        // one object.
        Ok(match value {
            serde_json::Value::Array(events) => events,
            event => vec![event],
        })
    }
}
