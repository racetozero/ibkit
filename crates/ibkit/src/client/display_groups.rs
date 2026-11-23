//! TWS display groups (the colored window links); see [`Client::display_groups`].

use super::Client;
use crate::ib::{Error, IB, Result};
use crate::state::{Collected, Event, ReqKey, RequestError, Subscriber};
use ibkit_tws::Incoming;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};

impl Client {
    /// TWS display groups: the colored groups that link TWS windows to one
    /// contract. Follow the contract that the user picks in TWS, or set it.
    pub fn display_groups(&self) -> DisplayGroups<'_> {
        DisplayGroups { ib: &self.ib }
    }
}

/// The contract of a display group.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum DisplayGroupContract {
    /// No contract is selected.
    Empty,
    /// The contract `con_id` at `exchange` (such as `SMART`).
    Contract { con_id: i32, exchange: String },
    /// A combo is selected. TWS does not say which.
    Combo,
}

impl DisplayGroupContract {
    /// TWS's contract info: `none`, `combo` or `conId@exchange` (such as
    /// `8314@SMART`).
    fn from_tws(info: &str) -> Option<Self> {
        match info {
            "none" => Some(Self::Empty),
            "combo" => Some(Self::Combo),
            _ => {
                let (con_id, exchange) = info.split_once('@')?;
                Some(Self::Contract {
                    con_id: con_id.parse().ok()?,
                    exchange: exchange.into(),
                })
            }
        }
    }
}

/// TWS display groups; see [`Client::display_groups`].
#[derive(Clone, Copy, Debug)]
pub struct DisplayGroups<'a> {
    ib: &'a IB,
}

impl DisplayGroups<'_> {
    /// The ids of the display groups in TWS (1 to 7, one per color), the
    /// most used first.
    pub async fn list(&self) -> Result<Vec<i32>> {
        let req_id = self.ib.client().next_req_id();
        let items = self
            .ib
            .request("queryDisplayGroups", ReqKey::Id(req_id), None, |c| {
                c.query_display_groups(req_id)
            })
            .await?;
        // TWS sends the ids separated by '|', such as "4|1|2".
        Ok(items
            .into_iter()
            .find_map(|item| match item {
                Collected::Msg(Incoming::DisplayGroupList { groups, .. }) => Some(groups),
                _ => None,
            })
            .unwrap_or_default()
            .split('|')
            .filter_map(|id| id.trim().parse().ok())
            .collect())
    }

    /// Follow the display group `group_id` (from [`DisplayGroups::list`]):
    /// [`DisplayGroupStream::next`] gives its contract now, then each time
    /// the user picks another one in TWS. Dropping the stream unsubscribes.
    pub fn subscribe(&self, group_id: i32) -> Result<DisplayGroupStream> {
        let req_id = self.ib.client().next_req_id();
        let (tx, updates) = mpsc::unbounded_channel();
        // Register before the request: TWS answers at once with the
        // current contract.
        self.ib
            .state()
            .subscribers
            .insert(req_id, Subscriber::DisplayGroup(tx));
        let stream = DisplayGroupStream {
            ib: self.ib.clone(),
            req_id,
            updates,
            events: self.ib.events(),
            open: true,
        };
        self.ib
            .client()
            .subscribe_to_group_events(req_id, group_id)?;
        Ok(stream)
    }
}

/// The contract of one display group as the user changes it; see
/// [`DisplayGroups::subscribe`].
#[derive(Debug)]
pub struct DisplayGroupStream {
    ib: IB,
    req_id: i32,
    updates: mpsc::UnboundedReceiver<String>,
    events: broadcast::Receiver<Event>,
    open: bool,
}

impl DisplayGroupStream {
    /// The group's contract after its next change. `None` after
    /// [`DisplayGroupStream::close`]; an error when TWS refuses the
    /// subscription or the connection closes. The stream ends after an
    /// error.
    pub async fn next(&mut self) -> Option<Result<DisplayGroupContract>> {
        while self.open {
            tokio::select! {
                biased;
                info = self.updates.recv() => {
                    let info = info?;
                    match DisplayGroupContract::from_tws(&info) {
                        Some(contract) => return Some(Ok(contract)),
                        None => tracing::warn!(info, "TWS sent display group contract info that ibkit does not know"),
                    }
                }
                event = self.events.recv() => match event {
                    Ok(Event::Error { req_id, code, message, .. })
                        if req_id == self.req_id && super::ends_request(code) =>
                    {
                        self.close();
                        return Some(Err(Error::Request(RequestError { req_id, code, message })));
                    }
                    Ok(Event::Disconnected(_)) | Err(broadcast::error::RecvError::Closed) => {
                        self.close();
                        return Some(Err(Error::Disconnected("the display group stream")));
                    }
                    _ => {}
                },
            }
        }
        None
    }

    /// Set the group's contract; see [`DisplayGroupHandle::update`].
    pub fn update(&self, contract: &DisplayGroupContract) -> Result<()> {
        self.handle().update(contract)
    }

    /// A handle that sets the group's contract while another task waits in
    /// [`DisplayGroupStream::next`].
    pub fn handle(&self) -> DisplayGroupHandle {
        DisplayGroupHandle {
            ib: self.ib.clone(),
            req_id: self.req_id,
        }
    }

    /// Unsubscribe from the group. Dropping the stream does the same.
    pub fn close(&mut self) {
        if std::mem::take(&mut self.open) {
            self.ib.state().subscribers.remove(&self.req_id);
            if self.ib.is_connected()
                && let Err(e) = self.ib.client().unsubscribe_from_group_events(self.req_id)
            {
                tracing::warn!(error = %e, "unsubscribing from the display group failed");
            }
        }
    }
}

/// Sets the contract of a followed display group; see
/// [`DisplayGroupStream::handle`]. Cheap to clone. TWS ties the update to the
/// subscription, so a handle works only while its stream is open.
#[derive(Clone, Debug)]
pub struct DisplayGroupHandle {
    ib: IB,
    req_id: i32,
}

impl DisplayGroupHandle {
    /// Set the group's contract: every TWS window of the group then shows
    /// it. `Empty` clears the selection. TWS cannot select a combo this
    /// way.
    pub fn update(&self, contract: &DisplayGroupContract) -> Result<()> {
        let info = match contract {
            DisplayGroupContract::Empty => "none".to_string(),
            DisplayGroupContract::Contract { con_id, exchange } => format!("{con_id}@{exchange}"),
            DisplayGroupContract::Combo => {
                return Err(Error::Invalid(
                    "the display group update got a Combo contract, but TWS sets a display group only to one contract or to none; give a Contract with its con id and exchange, or Empty".into(),
                ));
            }
        };
        if !self.ib.state().subscribers.contains_key(&self.req_id) {
            return Err(Error::Invalid(
                "the display group update came after its subscription closed, but TWS updates only a followed group; subscribe to the group again and update through the new stream".into(),
            ));
        }
        Ok(self.ib.client().update_display_group(self.req_id, &info)?)
    }
}

impl Drop for DisplayGroupStream {
    fn drop(&mut self) {
        self.close();
    }
}
