//! Financial advisor configuration; see [`Client::advisor`].

use super::Client;
use crate::ib::{Error, IB, Result};
use ibkit_tws::server_versions::FA_PROFILE_DESUPPORT;
use serde::{Deserialize, Serialize};

impl Client {
    /// The financial advisor (FA) configuration of an advisor login:
    /// account groups and account aliases, as TWS's XML.
    pub fn advisor(&self) -> Advisor<'_> {
        Advisor { ib: &self.ib }
    }
}

/// Which part of the FA configuration to read or replace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AdvisorData {
    Groups,
    /// Allocation profiles. TWS merged them into groups and refuses them
    /// from server version 177 (TWS 10.x).
    Profiles,
    Aliases,
}

/// Financial advisor configuration; see [`Client::advisor`].
#[derive(Clone, Copy, Debug)]
pub struct Advisor<'a> {
    ib: &'a IB,
}

impl Advisor<'_> {
    /// The TWS FA data type of `data`. The official client refuses
    /// profiles from server version 177 with error 585 and sends nothing.
    fn data_type(&self, data: AdvisorData) -> Result<i32> {
        let server_version = self.ib.client().server_version();
        match data {
            AdvisorData::Groups => Ok(1),
            AdvisorData::Profiles if server_version >= FA_PROFILE_DESUPPORT => {
                Err(Error::Invalid(format!(
                    "the advisor request asked for profiles, but this TWS (server version {server_version}) has none: TWS merged FA profiles into groups at version {FA_PROFILE_DESUPPORT}; ask for groups instead"
                )))
            }
            AdvisorData::Profiles => Ok(2),
            AdvisorData::Aliases => Ok(3),
        }
    }

    /// The XML of `data`.
    pub async fn read(&self, data: AdvisorData) -> Result<String> {
        self.ib.request_fa(self.data_type(data)?).await
    }

    /// Replace `data` with `xml`, in the format that [`Advisor::read`]
    /// returns, and wait until TWS has applied it. Returns TWS's
    /// confirmation text.
    pub async fn replace(&self, data: AdvisorData, xml: &str) -> Result<String> {
        self.ib.replace_fa(self.data_type(data)?, xml).await
    }
}
