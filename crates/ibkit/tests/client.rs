//! End-to-end tests of `ibkit::Client` against the fake TWS server.

mod support;

use ibkit::tws::testing::{FakeTws, FakeTwsConfig};
use ibkit::{Client, Contract, Error, MarketData, Order, Side, TradeStatus, TradeUpdate};
use support::{ACCOUNT, WAIT, responder};

async fn connect() -> (Client, FakeTws) {
    let tws = FakeTws::with(
        FakeTwsConfig {
            server_version: 178,
            next_valid_id: 1000,
            accounts: ACCOUNT.into(),
        },
        responder(),
    )
    .await;
    let ib = Client::connect(&format!("127.0.0.1:{}", tws.port()))
        .client_id(1)
        .request_timeout(Some(WAIT))
        .await
        .expect("connect");
    (ib, tws)
}

fn stock(symbol: &str) -> Contract {
    Contract::stock(symbol, "SMART", "USD")
}

#[tokio::test]
async fn an_address_without_a_port_is_refused() {
    let err = Client::connect("localhost").await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
    assert!(err.to_string().contains("127.0.0.1:7497"), "{err}");
}

#[tokio::test]
async fn connect_loads_the_accounts() {
    let (ib, _tws) = connect().await;
    assert_eq!(ib.accounts(), vec![ACCOUNT]);
    assert_eq!(ib.server_version(), 178);
}

#[tokio::test]
async fn resolve_returns_the_one_matching_contract() {
    let (ib, _tws) = connect().await;
    let aapl = ib.contracts().stock("AAPL").await.unwrap();
    assert_eq!(
        (
            aapl.con_id,
            aapl.exchange.as_str(),
            aapl.primary_exchange.as_str()
        ),
        (265598, "SMART", "NASDAQ")
    );
    // A resolved contract needs no second request.
    assert_eq!(ib.contracts().resolve(&aapl).await.unwrap(), aapl);
}

#[tokio::test]
async fn resolve_says_why_it_cannot_pick_one_contract() {
    let (ib, _tws) = connect().await;
    let err = ib.contracts().resolve(&stock("XYZ")).await.unwrap_err();
    assert!(matches!(err, Error::ContractNotFound(_)), "{err}");
    assert!(err.to_string().contains("STK XYZ SMART USD"), "{err}");

    match ib.contracts().resolve(&stock("AMB")).await.unwrap_err() {
        Error::AmbiguousContract { candidates, .. } => {
            let ids: Vec<i32> = candidates.iter().map(|c| c.con_id).collect();
            assert_eq!(ids, vec![265598, 265599]);
        }
        err => panic!("expected an ambiguous contract, got {err}"),
    }
}

#[tokio::test]
async fn quote_returns_a_snapshot_without_placeholder_values() {
    let (ib, _tws) = connect().await;
    let q = ib.market().quote(&stock("AAPL")).await.unwrap();
    assert_eq!(
        (q.bid, q.ask, q.last, q.volume),
        (Some(150.25), Some(150.5), Some(150.4), Some(12345.0))
    );
    assert_eq!(q.mid(), Some(150.375));
    assert_eq!((q.open, q.close), (None, None));
    assert_eq!(q.data, MarketData::Live);
}

#[tokio::test]
async fn quote_fails_with_the_tws_error() {
    let (ib, _tws) = connect().await;
    let err = ib.market().quote(&stock("NOPERM")).await.unwrap_err();
    assert_eq!(err.code(), Some(354), "{err}");
}

#[tokio::test]
async fn a_stream_yields_quotes_and_cancels_when_dropped() {
    let (ib, mut tws) = connect().await;
    let aapl = stock("AAPL");
    let mut quotes = ib.market().stream(&aapl).unwrap();
    let q = tokio::time::timeout(WAIT, quotes.next())
        .await
        .expect("a quote within 5 s")
        .expect("open stream")
        .unwrap();
    assert_eq!((q.bid, q.ask), (Some(150.25), Some(150.5)));

    let err = ib.market().stream(&aapl).unwrap_err();
    assert!(err.to_string().contains("already open"), "{err}");

    drop(quotes);
    let cancel = tokio::time::timeout(WAIT, tws.next_request_with_id(2))
        .await
        .expect("CANCEL_MKT_DATA within 5 s");
    assert_eq!(cancel[0], "2");
    assert!(
        ib.market().stream(&aapl).is_ok(),
        "the contract can stream again"
    );
}

#[tokio::test]
async fn a_refused_stream_ends_with_the_error() {
    let (ib, _tws) = connect().await;
    let mut quotes = ib.market().stream(&stock("NOPERM")).unwrap();
    let err = tokio::time::timeout(WAIT, quotes.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(err.code(), Some(354), "{err}");
    assert!(quotes.next().await.is_none());
}

#[tokio::test]
async fn a_filled_order_is_done_with_its_fill() {
    let (ib, _tws) = connect().await;
    let trade = ib
        .orders()
        .place(&stock("AAPL"), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    let status = tokio::time::timeout(WAIT, trade.done()).await.unwrap();
    assert_eq!(status.unwrap(), TradeStatus::Filled);
    assert_eq!((trade.filled(), trade.remaining()), (100.0, 0.0));
    assert_eq!(trade.avg_fill_price(), Some(150.0));

    // Taken after the order is done, the updates replay its history and end.
    let mut updates = trade.updates();
    let mut seen = Vec::new();
    while let Some(update) = updates.next().await {
        seen.push(match update {
            TradeUpdate::Status { status } => format!("{status:?}"),
            TradeUpdate::Fill { fill } => format!("fill {}", fill.execution.shares),
        });
    }
    assert_eq!(seen, ["PendingSubmit", "Submitted", "fill 100", "Filled"]);
}

#[tokio::test]
async fn a_rejected_order_fails_with_the_reason() {
    let (ib, _tws) = connect().await;
    let trade = ib
        .orders()
        .place(&stock("REJ"), Order::limit(Side::Buy, 1.0, 1.0))
        .unwrap();
    match tokio::time::timeout(WAIT, trade.done()).await.unwrap() {
        Err(Error::OrderRejected { code, message, .. }) => {
            assert_eq!(code, 201);
            assert!(message.contains("no trading permissions"), "{message}");
        }
        other => panic!("expected a rejection, got {other:?}"),
    }
}

#[tokio::test]
async fn an_order_refused_with_321_is_rejected_at_once() {
    let (ib, _tws) = connect().await;
    let trade = ib
        .orders()
        .place(&stock("NOACCT"), Order::limit(Side::Buy, 1.0, 1.0))
        .unwrap();
    // Within the 5 s request timeout: the trade does not wait for TWS.
    match tokio::time::timeout(WAIT, trade.done()).await.unwrap() {
        Err(Error::OrderRejected { code, message, .. }) => {
            assert_eq!(code, 321);
            assert!(message.contains("account code is required"), "{message}");
        }
        other => panic!("expected a rejection with 321, got {other:?}"),
    }
    assert_eq!(trade.status(), TradeStatus::Cancelled);
    assert_eq!(
        trade.advanced_reject().as_deref(),
        Some(r#"{"rejectReason":"account"}"#)
    );
}

#[tokio::test]
async fn a_held_order_says_why() {
    let (ib, _tws) = connect().await;
    let trade = ib
        .orders()
        .place(&stock("HELD"), Order::market(Side::Sell, 100.0))
        .unwrap();
    let mut updates = trade.updates();
    while let Some(update) = tokio::time::timeout(WAIT, updates.next()).await.unwrap() {
        if update
            == (TradeUpdate::Status {
                status: TradeStatus::PreSubmitted,
            })
        {
            break;
        }
    }
    assert_eq!(trade.why_held().as_deref(), Some("locate"));
    assert_eq!(
        (trade.last_fill_price(), trade.market_cap_price()),
        (None, None)
    );
}

#[tokio::test]
async fn close_sends_a_cancel_queued_just_before_it() {
    let (ib, mut tws) = connect().await;
    let trade = ib
        .orders()
        .place(&stock("MSFT"), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    // Nothing yields between the cancel and the close, so the writer has
    // not sent the cancel yet when the close starts.
    trade.cancel().unwrap();
    ib.close().await;
    assert!(!ib.is_connected());
    let cancel = tws.next_request_with_id(4).await;
    assert_eq!(cancel[2], trade.order_id().to_string());
}

#[tokio::test]
async fn close_sends_the_cancel_while_tws_floods_the_connection() {
    // TWS answers the order with a flood of ticks, so the client still has
    // unread data when it closes.
    let base = responder();
    let flood: ibkit::tws::testing::Responder = std::sync::Arc::new(move |req: &[String]| {
        let mut out = base(req);
        if req[0] == "3" {
            out.extend((0..100_000).map(|_| ibkit::tws::tws_msg![1, 6, 99999, 1, 1.5, 100, 0]));
        }
        out
    });
    let mut tws = FakeTws::with(
        FakeTwsConfig {
            server_version: 178,
            next_valid_id: 1000,
            accounts: ACCOUNT.into(),
        },
        flood,
    )
    .await;
    let ib = Client::connect(&format!("127.0.0.1:{}", tws.port()))
        .request_timeout(Some(WAIT))
        .await
        .unwrap();
    let trade = ib
        .orders()
        .place(&stock("MSFT"), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    tws.next_request_with_id(3).await;
    trade.cancel().unwrap();
    ib.close().await;
    let cancel = tws.next_request_with_id(4).await;
    assert_eq!(cancel[2], trade.order_id().to_string());
}

#[tokio::test]
async fn a_cancelled_order_is_done_as_cancelled() {
    let (ib, _tws) = connect().await;
    let trade = ib
        .orders()
        .place(&stock("MSFT"), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    assert_eq!(ib.orders().open().len(), 1);
    trade.cancel().unwrap();
    let status = tokio::time::timeout(WAIT, trade.done()).await.unwrap();
    assert_eq!(status.unwrap(), TradeStatus::Cancelled);
    assert!(ib.orders().open().is_empty());
}

#[tokio::test]
async fn modify_sends_the_new_order_under_the_same_id() {
    let (ib, mut tws) = connect().await;
    let trade = ib
        .orders()
        .place(&stock("MSFT"), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    let first = tokio::time::timeout(WAIT, tws.next_request_with_id(3))
        .await
        .unwrap();
    let mut order = trade.order();
    order.lmt_price = 149.5;
    trade.modify(order).unwrap();
    let second = tokio::time::timeout(WAIT, tws.next_request_with_id(3))
        .await
        .unwrap();
    assert_eq!(first[1], second[1], "same order id");
    assert!(second.contains(&"149.5".to_string()), "{second:?}");
}

#[tokio::test]
async fn place_refuses_an_order_that_has_an_id() {
    let (ib, _tws) = connect().await;
    let order = Order {
        order_id: 7,
        ..Order::market(Side::Sell, 1.0)
    };
    let err = ib.orders().place(&stock("AAPL"), order).unwrap_err();
    assert!(err.to_string().contains("modify"), "{err}");
}

#[tokio::test]
async fn a_warned_order_that_is_cancelled_is_not_a_rejection() {
    let (ib, _tws) = connect().await;
    let trade = ib
        .orders()
        .place(&stock("WARN"), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    let mut updates = trade.updates();
    while let Some(update) = tokio::time::timeout(WAIT, updates.next()).await.unwrap() {
        if update
            == (TradeUpdate::Status {
                status: TradeStatus::Submitted,
            })
        {
            break;
        }
    }
    trade.cancel().unwrap();
    let status = tokio::time::timeout(WAIT, trade.done()).await.unwrap();
    assert_eq!(status.unwrap(), TradeStatus::Cancelled);
}

#[tokio::test]
async fn a_trade_keeps_the_state_of_its_open_order() {
    let (ib, _tws) = connect().await;
    let trade = ib
        .orders()
        .place(&stock("MSFT"), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    let mut updates = trade.updates();
    while trade.order_state().is_none() {
        tokio::time::timeout(WAIT, updates.next())
            .await
            .expect("an open order within 5 s")
            .expect("updates until the open order");
    }
    assert_eq!(trade.order_state().unwrap().status, "Submitted");
}

#[tokio::test]
async fn a_short_sale_is_sent_as_sshort() {
    let (ib, mut tws) = connect().await;
    ib.orders()
        .place(&stock("MSFT"), Order::limit(Side::SellShort, 100.0, 150.0))
        .unwrap();
    let request = tokio::time::timeout(WAIT, tws.next_request_with_id(3))
        .await
        .unwrap();
    assert!(request.contains(&"SSHORT".to_string()), "{request:?}");
}
