//! The TWS API settings that [`Client::config`] reads and
//! [`Client::update_config`] changes (server version 219 and 221 or newer).
//!
//! The types follow IB's protobuf messages (`ConfigResponse`,
//! `UpdateConfigRequest`, `UpdateConfigResponse`). A setting that TWS did not
//! send, or that an update leaves as it is, is `None`. TWS does not document
//! the values of its text settings (log level, logoff type, ...), so they are
//! strings as TWS sends them.

use super::Client;
use crate::ib::{Error, Result};
use serde::{Deserialize, Serialize};

/// The TWS settings that the API can read and change.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TwsConfig {
    pub lock_and_exit: Option<LockAndExitConfig>,
    /// The confirmation messages of TWS, each with whether it shows.
    pub messages: Vec<MessageConfig>,
    pub api: Option<ApiConfig>,
    pub orders: Option<OrdersConfig>,
}

/// Auto logoff or restart.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LockAndExitConfig {
    pub auto_logoff_time: Option<String>,
    pub auto_logoff_period: Option<String>,
    pub auto_logoff_type: Option<String>,
}

/// A TWS confirmation message.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MessageConfig {
    pub id: Option<i32>,
    pub title: Option<String>,
    pub message: Option<String>,
    pub default_action: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ApiConfig {
    pub precautions: Option<ApiPrecautions>,
    pub settings: Option<ApiSettings>,
}

/// Global Configuration > API > Precautions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ApiPrecautions {
    pub bypass_order_precautions: Option<bool>,
    pub bypass_bond_warning: Option<bool>,
    pub bypass_negative_yield_confirmation: Option<bool>,
    pub bypass_called_bond_warning: Option<bool>,
    pub bypass_same_action_pair_trade_warning: Option<bool>,
    pub bypass_flagged_accounts_warning: Option<bool>,
    pub bypass_price_based_volatility_warning: Option<bool>,
    pub bypass_redirect_order_warning: Option<bool>,
    pub bypass_no_overfill_protection: Option<bool>,
    #[serde(rename = "bypassRouteMarketableToBBO")]
    pub bypass_route_marketable_to_bbo: Option<bool>,
}

/// Global Configuration > API > Settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ApiSettings {
    pub read_only_api: Option<bool>,
    pub total_quantity_for_mutual_funds: Option<bool>,
    pub download_open_orders_on_connection: Option<bool>,
    pub include_virtual_fx_positions: Option<bool>,
    #[serde(rename = "prepareDailyPnL")]
    pub prepare_daily_pnl: Option<bool>,
    pub send_status_updates_for_volatility_orders: Option<bool>,
    pub encode_api_messages: Option<String>,
    pub socket_port: Option<i32>,
    pub use_negative_auto_range: Option<bool>,
    pub create_api_message_log_file: Option<bool>,
    pub include_market_data_in_log_file: Option<bool>,
    pub expose_trading_schedule_to_api: Option<bool>,
    pub split_insured_deposit_from_cash_balance: Option<bool>,
    pub send_zero_positions_for_today_only: Option<bool>,
    pub let_api_account_requests_switch_subscription: Option<bool>,
    pub use_account_groups_with_allocation_methods: Option<bool>,
    pub logging_level: Option<String>,
    pub master_client_id: Option<i32>,
    pub bulk_data_timeout: Option<i32>,
    pub component_exch_separator: Option<String>,
    #[serde(rename = "showForexDataIn1_10Pips")]
    pub show_forex_data_in_tenth_pips: Option<bool>,
    #[serde(rename = "allowForexTradingIn1_10Pips")]
    pub allow_forex_trading_in_tenth_pips: Option<bool>,
    pub round_account_values_to_nearest_whole_number: Option<bool>,
    pub send_market_data_in_lots_for_us_stocks: Option<bool>,
    pub show_advanced_order_reject_in_ui: Option<bool>,
    pub reject_messages_above_max_rate: Option<bool>,
    pub maintain_connection_on_incorrect_fields: Option<bool>,
    pub compatibility_mode_nasdaq_stocks: Option<bool>,
    pub send_instrument_timezone: Option<String>,
    pub send_forex_data_in_compatibility_mode: Option<bool>,
    pub maintain_and_resubmit_orders_on_reconnect: Option<bool>,
    pub historical_data_max_size: Option<i32>,
    pub auto_report_netting_event_contract_trades: Option<bool>,
    pub option_exercise_request_type: Option<String>,
    pub allow_localhost_only: Option<bool>,
    #[serde(rename = "trustedIPs")]
    pub trusted_ips: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OrdersConfig {
    pub smart_routing: Option<SmartRoutingConfig>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SmartRoutingConfig {
    pub seek_price_improvement: Option<bool>,
    pub pre_open_reroute: Option<bool>,
    pub do_not_route_to_dark_pools: Option<bool>,
    pub default_algorithm: Option<String>,
}

/// A change of the TWS settings: the settings to set (`None` keeps a
/// setting), the warnings of an earlier attempt that you accept, and
/// whether to reset the API order id sequence.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConfigUpdate {
    #[serde(flatten)]
    pub config: TwsConfig,
    pub accepted_warnings: Vec<ConfigWarning>,
    #[serde(rename = "resetAPIOrderSequence")]
    pub reset_api_order_sequence: Option<bool>,
}

/// A warning about a change; TWS applies the change only when the next
/// [`ConfigUpdate::accepted_warnings`] has it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConfigWarning {
    pub message_id: Option<i32>,
    pub title: Option<String>,
    pub message: Option<String>,
}

/// TWS's answer to a [`ConfigUpdate`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConfigUpdateResult {
    pub status: Option<String>,
    pub message: Option<String>,
    pub changed_fields: Vec<String>,
    pub errors: Vec<String>,
    /// Accept these in a new update to apply the change.
    pub warnings: Vec<ConfigWarning>,
}

/// The JSON form of a protobuf message, as the typed value.
fn typed<T: serde::de::DeserializeOwned>(what: &str, json: serde_json::Value) -> Result<T> {
    serde_json::from_value(json).map_err(|e| {
        Error::Invalid(format!(
            "TWS sent a {what} that does not have the form of IB's protobuf schema ({e}); report this with the TWS version"
        ))
    })
}

impl Client {
    /// The TWS API settings (server version 219 or newer).
    pub async fn config(&self) -> Result<TwsConfig> {
        typed("ConfigResponse", self.ib.req_config().await?)
    }

    /// Change TWS API settings (server version 221 or newer). Read
    /// [`ConfigUpdateResult::errors`] and `warnings`: TWS can refuse a
    /// change without a TWS error.
    pub async fn update_config(&self, update: &ConfigUpdate) -> Result<ConfigUpdateResult> {
        let request = serde_json::to_value(update).map_err(|e| Error::Invalid(e.to_string()))?;
        typed(
            "UpdateConfigResponse",
            self.ib.update_config(&request).await?,
        )
    }
}
