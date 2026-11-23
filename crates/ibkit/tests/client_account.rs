//! End-to-end tests of the account, orders and connection parts of
//! `ibkit::Client` against the fake TWS server.

mod support;

use chrono::{TimeZone, Utc};
use ibkit::tws::testing::{FakeTws, FakeTwsConfig, Responder};
use ibkit::{
    AccountTag, AccountUpdate, Client, Connect, Contract, Error, ErrorKind, ExecutionFilter,
    ExerciseAction, ExerciseOptions, LogLevel, Order, OrderBound, Side, TradeStatus, VerifyAnswer,
    VerifyChallenge,
};
use std::time::Duration;
use support::{ACCOUNT, PORTFOLIO_ACCOUNT, WAIT, responder};

async fn fake_tws(server_version: i32, responder: Responder) -> FakeTws {
    FakeTws::with(
        FakeTwsConfig {
            server_version,
            next_valid_id: 1000,
            accounts: ACCOUNT.into(),
        },
        responder,
    )
    .await
}

fn options(tws: &FakeTws) -> Connect {
    Client::connect(&format!("127.0.0.1:{}", tws.port()))
        .client_id(1)
        .request_timeout(Some(WAIT))
}

async fn connect() -> (Client, FakeTws) {
    let tws = fake_tws(178, responder()).await;
    let ib = options(&tws).await.expect("connect");
    (ib, tws)
}

async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, f)
        .await
        .unwrap_or_else(|_| panic!("{what} within 5 s"))
}

fn stock(symbol: &str) -> Contract {
    Contract::stock(symbol, "SMART", "USD")
}

// ---- connection -------------------------------------------------------------

#[tokio::test]
async fn connect_sends_the_connect_options_and_capabilities() {
    let mut tws = fake_tws(178, responder()).await;
    let _ib = options(&tws)
        .connect_options("+PACEAPI")
        .optional_capabilities("cap1")
        .await
        .unwrap();
    assert!(
        tws.handshake().unwrap().ends_with(" +PACEAPI"),
        "{:?}",
        tws.handshake()
    );
    let start = tws.next_request_with_id(71).await;
    assert_eq!(start, ["71", "2", "1", "cap1"]);
}

#[tokio::test]
async fn connect_loads_only_what_orders_need_at_startup() {
    let mut tws = fake_tws(178, responder()).await;
    let ib = options(&tws).await.unwrap();
    ib.server_time().await.unwrap();
    let mut ids = Vec::new();
    loop {
        let r = tws.next_request().await;
        if r[0] == "49" {
            break;
        }
        ids.push(r[0].clone());
    }
    // START_API, open orders and executions; no positions or account updates.
    assert_eq!(ids, ["71", "5", "7"]);
}

#[tokio::test]
async fn connect_fails_when_the_open_orders_cannot_be_loaded() {
    let silent: Responder = std::sync::Arc::new(|_: &[String]| Vec::new());
    let tws = fake_tws(178, silent).await;
    let err = options(&tws)
        .timeout(Duration::from_millis(300))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Sync(_)), "{err}");
    assert!(err.to_string().contains("open orders"), "{err}");
}

fn sign(c: &VerifyChallenge) -> Result<VerifyAnswer, String> {
    Ok(VerifyAnswer {
        api_data: format!("signed:{}", c.api_data),
        xyz_response: c.xyz_challenge.as_ref().map(|x| format!("{x}-answer")),
    })
}

#[tokio::test]
async fn verify_signs_the_challenge_right_after_the_api_starts() {
    let mut tws = fake_tws(178, responder()).await;
    let ib = options(&tws)
        .verify("ibkit-test", "1.0", None, sign)
        .await
        .unwrap();
    assert!(ib.is_connected());
    // IB's client sends START_API at connect and the verification after it.
    assert_eq!(tws.next_request().await[0], "71");
    assert_eq!(tws.next_request().await, ["65", "1", "ibkit-test", "1.0"]);
    assert_eq!(
        tws.next_request().await,
        ["66", "1", "signed:challenge:ibkit-test"]
    );
}

#[tokio::test]
async fn verify_with_an_isv_key_answers_the_xyz_challenge() {
    let mut tws = fake_tws(178, responder()).await;
    options(&tws)
        .verify("app", "1.0", Some("isv-key"), sign)
        .await
        .unwrap();
    assert_eq!(tws.next_request().await[0], "71");
    assert_eq!(
        tws.next_request().await,
        ["72", "1", "app", "1.0", "isv-key"]
    );
    assert_eq!(
        tws.next_request().await,
        ["73", "1", "signed:challenge:isv-key", "xyz-answer"]
    );
}

#[tokio::test]
async fn a_refused_verification_fails_connect() {
    let tws = fake_tws(178, responder()).await;
    let err = options(&tws)
        .verify("other-app", "1.0", None, sign)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("the signature is not valid"),
        "{err}"
    );
}

#[tokio::test]
async fn a_failing_signer_fails_connect_with_its_message() {
    let tws = fake_tws(178, responder()).await;
    let err = options(&tws)
        .verify("ibkit-test", "1.0", None, |_: &VerifyChallenge| {
            Err("the signing key is locked".to_string())
        })
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Connection, "{err}");
    assert!(
        err.to_string().contains("the signing key is locked"),
        "{err}"
    );
}

#[tokio::test]
async fn server_time_is_in_seconds_before_version_197() {
    let (ib, _tws) = connect().await;
    assert_eq!(
        ib.server_time().await.unwrap(),
        Utc.timestamp_opt(1767225600, 0).unwrap()
    );
}

#[tokio::test]
async fn server_time_has_milliseconds_from_version_197() {
    let tws = fake_tws(200, responder()).await;
    let ib = options(&tws).await.unwrap();
    assert_eq!(
        ib.server_time().await.unwrap(),
        Utc.timestamp_millis_opt(1767225600123).unwrap()
    );
}

#[tokio::test]
async fn set_log_level_sends_the_tws_level() {
    let (ib, mut tws) = connect().await;
    ib.set_log_level(LogLevel::Detail).unwrap();
    assert_eq!(tws.next_request_with_id(14).await, ["14", "1", "5"]);
}

#[tokio::test]
async fn user_info_has_the_white_branding_id() {
    let (ib, _tws) = connect().await;
    let info = ib.user_info().await.unwrap();
    assert_eq!(info.white_branding_id.as_deref(), Some("brand-1"));
}

/// Server at version 226: the startup requests and the config requests are
/// protobuf.
fn config_responder() -> Responder {
    use ibkit::tws::pb::PbMsg;
    use ibkit::tws::proto::*;
    use ibkit::tws::testing::{protobuf, unhex};
    std::sync::Arc::new(|req: &[String]| {
        if req.get(1).map(String::as_str) != Some("protobuf") {
            return vec![];
        }
        let body = unhex(&req[2]);
        let m = PbMsg::parse(&body).unwrap();
        match req[0].as_str() {
            "5" => vec![protobuf(53, |_| {})],
            "7" => {
                let r = m.int(execution_request::REQ_ID);
                vec![protobuf(55, |w| w.i32(execution_details_end::REQ_ID, r))]
            }
            "108" => {
                let r = m.int(config_request::REQ_ID);
                vec![protobuf(110, |w| {
                    w.i32(config_response::REQ_ID, r);
                    w.msg(config_response::MESSAGES, |w| {
                        w.i32(message_config::ID, 7);
                        w.bool(message_config::ENABLED, true);
                    });
                    w.msg(config_response::API, |w| {
                        w.msg(api_config::SETTINGS, |w| {
                            w.bool(api_settings_config::READ_ONLY_API, true);
                            w.i32(api_settings_config::SOCKET_PORT, 7497);
                            w.str(api_settings_config::TRUSTED_I_PS, "10.0.0.1");
                        });
                    });
                })]
            }
            "109" => {
                let r = m.int(update_config_request::REQ_ID);
                let read_only = m
                    .msg(update_config_request::API)
                    .and_then(|a| a.msg(api_config::SETTINGS))
                    .map(|s| s.int(api_settings_config::READ_ONLY_API));
                vec![protobuf(111, |w| {
                    w.i32(update_config_response::REQ_ID, r);
                    w.str(update_config_response::STATUS, "SUCCESS");
                    if read_only == Some(0) {
                        w.str(update_config_response::CHANGED_FIELDS, "readOnlyApi");
                    }
                    w.msg(update_config_response::WARNINGS, |w| {
                        w.i32(update_config_warning::MESSAGE_ID, 3);
                        w.str(update_config_warning::TITLE, "Read-only");
                    });
                })]
            }
            _ => vec![],
        }
    })
}

#[tokio::test]
async fn config_reads_and_updates_the_typed_settings() {
    let tws = fake_tws(226, config_responder()).await;
    let ib = options(&tws).await.unwrap();

    let config = ib.config().await.unwrap();
    let settings = config.api.unwrap().settings.unwrap();
    assert_eq!(settings.read_only_api, Some(true));
    assert_eq!(settings.socket_port, Some(7497));
    assert_eq!(settings.trusted_ips, ["10.0.0.1"]);
    assert_eq!(settings.master_client_id, None);
    assert_eq!(config.messages[0].id, Some(7));

    let update = ibkit::ConfigUpdate {
        config: ibkit::TwsConfig {
            api: Some(ibkit::ApiConfig {
                settings: Some(ibkit::ApiSettings {
                    read_only_api: Some(false),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    let result = ib.update_config(&update).await.unwrap();
    assert_eq!(result.status.as_deref(), Some("SUCCESS"));
    assert_eq!(result.changed_fields, ["readOnlyApi"]);
    assert_eq!(result.warnings[0].message_id, Some(3));
}

#[tokio::test]
async fn config_needs_server_version_219() {
    let (ib, _tws) = connect().await;
    let err = ib.config().await.unwrap_err();
    assert!(err.to_string().contains("219"), "{err}");
}

// ---- orders -----------------------------------------------------------------

#[tokio::test]
async fn place_takes_ids_from_next_valid_id_upward() {
    let (ib, mut tws) = connect().await;
    let a = ib
        .orders()
        .place(&stock("MSFT"), Order::limit(Side::Buy, 1.0, 1.0))
        .unwrap();
    let b = ib
        .orders()
        .place(&stock("MSFT"), Order::limit(Side::Buy, 1.0, 1.0))
        .unwrap();
    assert!(a.order_id() >= 1000 && b.order_id() > a.order_id());
    assert_eq!(
        tws.next_request_with_id(3).await[1],
        a.order_id().to_string()
    );
}

#[tokio::test]
async fn all_open_returns_the_orders_of_every_client() {
    let (ib, mut tws) = connect().await;
    let trades = ib.orders().all_open().await.unwrap();
    assert_eq!(trades.len(), 1);
    let other = &trades[0];
    assert_eq!(
        (
            other.order_id(),
            other.order().client_id,
            other.contract().symbol.as_str()
        ),
        (2001, 7, "OTHER")
    );
    assert_eq!(tws.next_request_with_id(16).await[0], "16");

    // TWS would read order id 2001 as an order of client 1.
    let err = other.cancel().unwrap_err();
    assert!(err.to_string().contains("client id 7"), "{err}");
    assert!(other.modify(other.order()).is_err());
    assert!(
        ib.orders().open().is_empty(),
        "open() has this client's orders only"
    );
}

#[tokio::test]
async fn bind_manual_orders_needs_client_id_0() {
    let (ib, _tws) = connect().await;
    let err = ib.orders().bind_manual_orders(true).unwrap_err();
    assert!(err.to_string().contains("client id 0"), "{err}");

    let mut tws = fake_tws(178, responder()).await;
    let ib = options(&tws).client_id(0).await.unwrap();
    ib.orders().bind_manual_orders(false).unwrap();
    // Client id 0 binds at connect, then the call unbinds.
    assert_eq!(tws.next_request_with_id(15).await, ["15", "1", "1"]);
    assert_eq!(tws.next_request_with_id(15).await, ["15", "1", "0"]);
}

#[tokio::test]
async fn completed_returns_the_order_with_its_status_and_time() {
    let (ib, _tws) = connect().await;
    let orders = ib.orders().completed(true).await.unwrap();
    assert_eq!(orders.len(), 1);
    let o = &orders[0];
    assert_eq!(o.contract.symbol, "AAPL");
    assert_eq!(o.order.perm_id, 1234567890);
    assert_eq!(o.status, TradeStatus::Filled);
    assert_eq!(o.completed_status, "Filled Size: 100");
    assert_eq!(
        o.completed_time,
        Some(Utc.with_ymd_and_hms(2026, 1, 2, 15, 0, 0).unwrap())
    );
}

#[tokio::test]
async fn executions_have_commissions_and_realized_pnl_only_when_set() {
    let (ib, mut tws) = connect().await;
    let filter = ExecutionFilter {
        symbol: Some("EXEC".into()),
        side: Some(Side::Buy),
        since: Some(Utc.with_ymd_and_hms(2026, 1, 2, 14, 30, 0).unwrap()),
        ..Default::default()
    };
    let fills = ib.orders().executions(&filter).await.unwrap();
    // The first REQ_EXECUTIONS is the startup load, without a filter.
    let request = loop {
        let r = tws.next_request_with_id(7).await;
        if r[6] == "EXEC" {
            break r;
        }
    };
    assert_eq!(
        &request[5..10],
        ["20260102-14:30:00", "EXEC", "", "", "BUY"]
    );

    let ids: Vec<&str> = fills.iter().map(|f| f.execution.exec_id.as_str()).collect();
    assert_eq!(ids, ["x1", "x2"]);
    assert_eq!(fills[0].commission_report.commission, 1.0);
    // An opening fill has no realized P&L; ib_async's 0 stays in the report.
    assert_eq!(fills[0].realized_pnl, None);
    assert_eq!(fills[0].commission_report.realized_pnl, 0.0);
    assert_eq!(fills[1].realized_pnl, Some(12.5));
}

#[tokio::test]
async fn a_placed_order_fill_has_no_realized_pnl_when_tws_sends_none() {
    let (ib, _tws) = connect().await;
    let trade = ib
        .orders()
        .place(&stock("AAPL"), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    within("the fill", trade.done()).await.unwrap();
    let fills = trade.fills();
    assert_eq!(fills[0].commission_report.commission, 1.0);
    assert_eq!(fills[0].realized_pnl, None);
}

#[tokio::test]
async fn exercise_sends_the_action_and_override() {
    let (ib, mut tws) = connect().await;
    let option = Contract {
        con_id: 555,
        exchange: "SMART".into(),
        ..Default::default()
    };
    ib.orders()
        .exercise(
            &option,
            ExerciseAction::Lapse,
            2,
            &ExerciseOptions {
                account: Some(ACCOUNT.into()),
                override_rules: true,
                ..Default::default()
            },
        )
        .unwrap();
    let r = tws.next_request_with_id(21).await;
    let n = r.len();
    assert_eq!(&r[n - 4..], ["2", "2", ACCOUNT, "1"], "{r:?}");

    let err = ib
        .orders()
        .exercise(
            &option,
            ExerciseAction::Exercise,
            0,
            &ExerciseOptions::default(),
        )
        .unwrap_err();
    assert!(err.to_string().contains("1 or more"), "{err}");
}

#[tokio::test]
async fn soft_dollar_tiers_are_listed() {
    let (ib, _tws) = connect().await;
    let tiers = ib.orders().soft_dollar_tiers().await.unwrap();
    assert_eq!(
        (tiers[0].name.as_str(), tiers[0].display_name.as_str()),
        ("TierA", "Tier A")
    );
}

#[tokio::test]
async fn preview_gives_the_margin_without_placing_the_order() {
    let (ib, _tws) = connect().await;
    let p = ib
        .orders()
        .preview(&stock("WHATIF"), &Order::limit(Side::Buy, 100.0, 150.0))
        .await
        .unwrap();
    assert_eq!(p.init_margin.change, Some(2500.5));
    assert_eq!((p.init_margin.before, p.init_margin.after), (None, None));
    assert_eq!(p.commission, Some(1.5));
    assert_eq!((p.min_commission, p.max_commission), (None, None));
    assert_eq!(p.commission_currency.as_deref(), Some("USD"));
    assert_eq!(p.warning, None);
    assert!(ib.orders().open().is_empty(), "no trade was placed");
}

#[tokio::test]
async fn preview_fails_with_the_tws_error() {
    let (ib, _tws) = connect().await;
    let err = ib
        .orders()
        .preview(&stock("NOMARGIN"), &Order::market(Side::Buy, 1.0))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(201), "{err}");
}

// ---- account ----------------------------------------------------------------

#[tokio::test]
async fn summary_returns_typed_values_and_cancels() {
    let (ib, mut tws) = connect().await;
    let values = ib
        .account()
        .summary(None, &[AccountTag::NetLiquidation, AccountTag::LedgerAll])
        .await
        .unwrap();
    let request = tws.next_request_with_id(62).await;
    assert_eq!(&request[3..], ["All", "NetLiquidation,$LEDGER:ALL"]);
    assert_eq!(tws.next_request_with_id(63).await[2], request[2]);

    assert_eq!(values.len(), 1);
    let v = &values[0];
    assert_eq!(
        (v.account.as_str(), v.tag.as_str()),
        (ACCOUNT, "NetLiquidation")
    );
    assert_eq!(v.amount, Some(100000.0));
    assert_eq!(v.currency.as_deref(), Some("USD"));
}

// ib_async treats 321 as a warning; here it ends the call instead of the
// request waiting for its time limit.
#[tokio::test]
async fn summary_fails_with_the_tws_error() {
    let (ib, mut tws) = connect().await;
    let err = ib
        .account()
        .summary(Some("NoSuchGroup"), &[])
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(321), "{err}");
    // Every standard tag was asked for, and the summary is cancelled.
    let request = tws.next_request_with_id(62).await;
    assert!(
        request[4].starts_with("AccountType,NetLiquidation"),
        "{request:?}"
    );
    assert!(request[4].ends_with("Leverage"), "{request:?}");
    tws.next_request_with_id(63).await;
}

#[tokio::test]
async fn values_returns_the_values_and_portfolio_and_unsubscribes() {
    let (ib, mut tws) = connect().await;
    let snapshot = ib.account().values(PORTFOLIO_ACCOUNT).await.unwrap();
    assert_eq!(
        tws.next_request_with_id(6).await,
        ["6", "2", "1", PORTFOLIO_ACCOUNT]
    );
    assert_eq!(
        tws.next_request_with_id(6).await,
        ["6", "2", "0", PORTFOLIO_ACCOUNT]
    );

    let tags: Vec<_> = snapshot
        .values
        .iter()
        .map(|v| (v.tag.as_str(), v.amount, v.currency.as_deref()))
        .collect();
    assert_eq!(
        tags,
        [
            ("NetLiquidation", Some(250000.5), Some("USD")),
            ("AccountType", None, None)
        ]
    );
    let item = &snapshot.portfolio[0];
    assert_eq!(
        (item.contract.symbol.as_str(), item.quantity),
        ("IBM", 10.0)
    );
    assert_eq!(item.unrealized_pnl, Some(50.0));
    assert_eq!(item.realized_pnl, None);
}

#[tokio::test]
async fn values_without_an_account_uses_the_only_one() {
    let (ib, mut tws) = connect().await;
    let snapshot = ib.account().values("").await.unwrap();
    assert_eq!(tws.next_request_with_id(6).await[3], ACCOUNT);
    assert_eq!(snapshot.values[0].tag, "NetLiquidation");
}

#[tokio::test]
async fn model_values_returns_the_values_and_cancels() {
    let (ib, mut tws) = connect().await;
    let values = ib.account().model_values(ACCOUNT, "", false).await.unwrap();
    let request = tws.next_request_with_id(76).await;
    assert_eq!(tws.next_request_with_id(77).await[2], request[2]);
    assert_eq!(values[0].tag, "CashBalance");
    assert_eq!(values[0].amount, Some(5000.0));
    assert_eq!(values[0].model_code, None);
}

#[tokio::test]
async fn positions_are_collected_then_cancelled() {
    let (ib, mut tws) = connect().await;
    let positions = ib.account().positions().await.unwrap();
    tws.next_request_with_id(61).await;
    tws.next_request_with_id(64).await;
    assert_eq!(positions.len(), 1);
    let p = &positions[0];
    assert_eq!(
        (p.contract.symbol.as_str(), p.quantity, p.avg_cost),
        ("IBM", 10.0, 120.5)
    );
}

#[tokio::test]
async fn model_positions_have_their_model_and_cancel() {
    let (ib, mut tws) = connect().await;
    let positions = ib.account().model_positions(ACCOUNT, "M1").await.unwrap();
    let request = tws.next_request_with_id(74).await;
    assert_eq!(tws.next_request_with_id(75).await[2], request[2]);
    assert_eq!(positions[0].model_code.as_deref(), Some("M1"));
    assert_eq!(positions[0].quantity, 10.0);
}

#[tokio::test]
async fn pnl_streams_values_with_none_for_unset_and_cancels_on_drop() {
    let (ib, mut tws) = connect().await;
    let mut stream = ib.account().pnl("", "PARTIAL").unwrap();
    let p = within("a P&L update", stream.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(p.daily_pnl, Some(10.5));
    assert_eq!((p.unrealized_pnl, p.realized_pnl), (None, None));

    let request = tws.next_request_with_id(92).await;
    assert_eq!(&request[2..], [ACCOUNT, "PARTIAL"]);
    drop(stream);
    assert_eq!(tws.next_request_with_id(93).await[1], request[1]);
    assert!(
        ib.account().pnl("", "PARTIAL").is_ok(),
        "it can stream again"
    );
}

#[tokio::test]
async fn a_refused_pnl_stream_ends_with_the_error() {
    let (ib, _tws) = connect().await;
    let mut stream = ib.account().pnl(ACCOUNT, "REFUSED").unwrap();
    let err = within("the error", stream.next())
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(err.code(), Some(321), "{err}");
    assert!(stream.next().await.is_none());
}

#[tokio::test]
async fn position_pnl_has_the_position_and_value() {
    let (ib, mut tws) = connect().await;
    let mut stream = ib.account().position_pnl("", "", 8314).unwrap();
    let p = within("a P&L update", stream.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            p.position,
            p.daily_pnl,
            p.unrealized_pnl,
            p.realized_pnl,
            p.value
        ),
        (Some(10.0), Some(1.5), Some(2.5), None, Some(1255.0))
    );
    stream.close();
    assert!(stream.next().await.is_none());
    let request = tws.next_request_with_id(94).await;
    assert_eq!(tws.next_request_with_id(95).await[1], request[1]);
}

#[tokio::test]
async fn family_codes_are_listed() {
    let (ib, _tws) = connect().await;
    let codes = ib.account().family_codes().await.unwrap();
    assert_eq!(
        (codes[0].account_id.as_str(), codes[0].family_code.as_str()),
        (ACCOUNT, "F1")
    );
}

// ---- live account data -------------------------------------------------------

#[tokio::test]
async fn a_summary_stream_keeps_the_values_coming_until_dropped() {
    let (ib, mut tws) = connect().await;
    let mut summary = ib
        .account()
        .summary_stream(Some("LIVE"), &[AccountTag::NetLiquidation])
        .unwrap();
    let req = tws.next_request_with_id(62).await;
    let first = within("the summary", summary.next())
        .await
        .unwrap()
        .unwrap();
    let change = within("a change", summary.next()).await.unwrap().unwrap();
    assert_eq!(
        (first.amount, change.amount, change.tag.as_str()),
        (Some(100000.0), Some(100250.5), "NetLiquidation")
    );
    drop(summary);
    let cancel = tws.next_request_with_id(63).await;
    assert_eq!(cancel[2], req[2], "the cancel names the request");
}

#[tokio::test]
async fn account_updates_stream_values_portfolio_and_time_and_allow_one_stream() {
    let (ib, mut tws) = connect().await;
    let mut updates = ib.account().updates(PORTFOLIO_ACCOUNT).unwrap();
    let mut seen = Vec::new();
    for _ in 0..4 {
        seen.push(within("an update", updates.next()).await.unwrap().unwrap());
    }
    assert!(matches!(&seen[0], AccountUpdate::Value { value } if value.tag == "NetLiquidation"));
    assert!(
        matches!(&seen[2], AccountUpdate::Portfolio { item } if item.contract.symbol == "IBM" && item.realized_pnl.is_none())
    );
    assert_eq!(
        seen[3],
        AccountUpdate::Time {
            time: chrono::NaiveTime::from_hms_opt(15, 30, 0).unwrap()
        }
    );
    let latest = updates.latest();
    assert_eq!((latest.values.len(), latest.portfolio.len()), (2, 1));

    // TWS has one account update subscription per connection.
    let err = ib.account().updates(PORTFOLIO_ACCOUNT).unwrap_err();
    assert!(
        err.to_string().contains("one account update subscription"),
        "{err}"
    );
    let err = ib.account().values(PORTFOLIO_ACCOUNT).await.unwrap_err();
    assert!(err.to_string().contains("close the stream first"), "{err}");

    drop(updates);
    assert_eq!(tws.next_request_with_id(6).await[2], "1");
    assert_eq!(
        tws.next_request_with_id(6).await,
        ["6", "2", "0", PORTFOLIO_ACCOUNT]
    );
    // After the stream closed, the one-shot call works again.
    let values = ib.account().values(PORTFOLIO_ACCOUNT).await.unwrap();
    assert_eq!(values.portfolio.len(), 1);
}

#[tokio::test]
async fn a_position_stream_gives_the_positions_and_allows_one_stream() {
    let (ib, mut tws) = connect().await;
    let mut positions = ib.account().positions_stream().unwrap();
    let p = within("a position", positions.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((p.contract.symbol.as_str(), p.quantity), ("IBM", 10.0));
    assert_eq!(positions.latest().len(), 1);
    let err = ib.account().positions_stream().unwrap_err();
    assert!(
        err.to_string().contains("one position subscription"),
        "{err}"
    );
    let err = ib.account().positions().await.unwrap_err();
    assert!(err.to_string().contains("close the stream first"), "{err}");
    drop(positions);
    assert_eq!(tws.next_request_with_id(64).await, ["64", "1"]);
}

#[tokio::test]
async fn model_streams_give_the_values_and_positions_of_a_model() {
    let (ib, mut tws) = connect().await;
    let mut values = ib.account().model_values_stream(ACCOUNT, "", true).unwrap();
    let req = tws.next_request_with_id(76).await;
    assert_eq!(
        req.last().map(String::as_str),
        Some("1"),
        "ledgerAndNLV: {req:?}"
    );
    let v = within("a value", values.next()).await.unwrap().unwrap();
    assert_eq!((v.tag.as_str(), v.amount), ("CashBalance", Some(5000.0)));

    let mut positions = ib
        .account()
        .model_positions_stream(ACCOUNT, "MODEL1")
        .unwrap();
    let p = within("a position", positions.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(p.model_code.as_deref(), Some("MODEL1"));
    drop(positions);
    assert_eq!(tws.next_request_with_id(75).await[0], "75");
}

#[tokio::test]
async fn bound_gives_each_order_that_tws_binds() {
    let tws = fake_tws(178, responder()).await;
    let ib = options(&tws).client_id(0).await.unwrap();
    let mut bound = ib.orders().bound();
    ib.orders().bind_manual_orders(true).unwrap();
    assert_eq!(
        within("a binding", bound.next()).await.unwrap().unwrap(),
        OrderBound {
            perm_id: 1234567890,
            client_id: 0,
            order_id: -5
        }
    );
    bound.close();
    assert!(bound.next().await.is_none());
}
