//! Contract reference data: details, option chains, price increments and
//! the exchanges behind SMART.

use super::Contracts;
use super::route::Route;
use crate::ib::Result;
use chrono::NaiveDate;
use ibkit_tws::Incoming;
use ibkit_tws::types::{Contract, ContractDetails, PriceIncrement, SmartComponent};
use serde::{Deserialize, Serialize};

/// The options on one underlying at one exchange; see
/// [`Contracts::option_chains`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionChain {
    pub exchange: String,
    pub underlying_con_id: i32,
    pub trading_class: String,
    pub multiplier: Option<f64>,
    /// Sorted, earliest first.
    pub expirations: Vec<NaiveDate>,
    /// Sorted, lowest first.
    pub strikes: Vec<f64>,
}

impl Contracts<'_> {
    /// Full details (trading hours, tick size, order types, ...) of every
    /// contract that matches `contract`.
    pub async fn details(&self, contract: &Contract) -> Result<Vec<ContractDetails>> {
        let c = contract.clone();
        let route = Route::open(
            self.ib,
            move |tws, id| tws.req_contract_details(id, &c),
            Some(Box::new(|tws, id| tws.cancel_contract_data(id))),
        )?;
        let mut details = Vec::new();
        route
            .answer("the contract details", |m| match m {
                Incoming::ContractDetails { details: d, .. }
                | Incoming::BondContractDetails { details: d, .. } => {
                    details.push(*d);
                    None
                }
                Incoming::ContractDetailsEnd { .. } => Some(std::mem::take(&mut details)),
                _ => None,
            })
            .await
    }

    /// The option chains of `underlying` (a stock, index or future), one
    /// per exchange and trading class, on `exchange` (TWS's
    /// `futFopExchange`: for a future, the exchange of its options; `None`
    /// for every exchange). An underlying without a conId is resolved
    /// first.
    pub async fn option_chains(
        &self,
        underlying: &Contract,
        exchange: Option<&str>,
    ) -> Result<Vec<OptionChain>> {
        let underlying = if underlying.con_id == 0 {
            self.resolve(underlying).await?
        } else {
            underlying.clone()
        };
        let exchange = exchange.unwrap_or_default().to_string();
        let route = Route::open(
            self.ib,
            move |tws, id| {
                tws.req_sec_def_opt_params(
                    id,
                    &underlying.symbol,
                    &exchange,
                    &underlying.sec_type,
                    underlying.con_id,
                )
            },
            None,
        )?;
        let mut chains = Vec::new();
        route
            .answer("the option chains", |m| match m {
                Incoming::SecurityDefinitionOptionParameter(p) => {
                    let mut expirations: Vec<NaiveDate> = p
                        .expirations
                        .iter()
                        .filter_map(|e| NaiveDate::parse_from_str(e, "%Y%m%d").ok())
                        .collect();
                    expirations.sort();
                    let mut strikes = p.strikes;
                    strikes.sort_by(f64::total_cmp);
                    chains.push(OptionChain {
                        exchange: p.exchange,
                        underlying_con_id: p.underlying_con_id,
                        trading_class: p.trading_class,
                        multiplier: p.multiplier.parse().ok(),
                        expirations,
                        strikes,
                    });
                    None
                }
                Incoming::SecurityDefinitionOptionParameterEnd { .. } => {
                    Some(std::mem::take(&mut chains))
                }
                _ => None,
            })
            .await
    }

    /// The price increments of market rule `rule_id`, from
    /// [`ContractDetails::market_rule_ids`]: from each `low_edge` price up,
    /// prices move in steps of `increment`.
    pub async fn market_rule(&self, rule_id: i32) -> Result<Vec<PriceIncrement>> {
        self.ib.req_market_rule(rule_id).await
    }

    /// The exchanges that SMART routes to, for the `bbo_exchange` of a
    /// [`crate::Quote`].
    pub async fn smart_components(&self, bbo_exchange: &str) -> Result<Vec<SmartComponent>> {
        self.ib.req_smart_components(bbo_exchange).await
    }
}
