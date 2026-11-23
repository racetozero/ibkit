//! End-to-end tests of market data, history and contract reference data
//! against the fake TWS server.

mod support;

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use ibkit::tws::testing::{FakeTws, FakeTwsConfig};
use ibkit::{
    BarSize, BarStreamOptions, Client, Contract, DepthOptions, Error, ErrorKind, GenericTick, Halt,
    MarketData, OrderBook, Period, QuoteOptions, RealTimeBarOptions, SnapshotOptions, Tick,
    TickKind, TickOptions, WhatToShow,
};
use std::sync::Arc;
use std::time::Duration;
use support::{ACCOUNT, WAIT, responder};

async fn connect_at(server_version: i32, request_timeout: Duration) -> (Client, FakeTws) {
    let answers = if server_version < 201 {
        responder()
    } else {
        // Only the startup load (open orders, executions) is answered.
        Arc::new(|req: &[String]| {
            use ibkit::tws::pb::PbMsg;
            use ibkit::tws::proto::{execution_details_end, execution_request};
            use ibkit::tws::testing::{protobuf, unhex};
            match (req[0].as_str(), req.get(1).map(String::as_str)) {
                ("5", Some("protobuf")) => vec![protobuf(53, |_| {})],
                ("7", Some("protobuf")) => {
                    let r = PbMsg::parse(&unhex(&req[2]))
                        .unwrap()
                        .int(execution_request::REQ_ID);
                    vec![protobuf(55, |w| w.i32(execution_details_end::REQ_ID, r))]
                }
                _ => Vec::new(),
            }
        })
    };
    let tws = FakeTws::with(
        FakeTwsConfig {
            server_version,
            next_valid_id: 1000,
            accounts: ACCOUNT.into(),
        },
        answers,
    )
    .await;
    let ib = Client::connect(&format!("127.0.0.1:{}", tws.port()))
        .timeout(Duration::from_millis(300))
        .request_timeout(Some(request_timeout))
        .await
        .expect("connect");
    (ib, tws)
}

async fn connect() -> (Client, FakeTws) {
    connect_at(178, WAIT).await
}

fn stock(symbol: &str) -> Contract {
    Contract::stock(symbol, "SMART", "USD")
}

fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, h, min, 0).unwrap()
}

async fn within<T>(f: impl Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, f)
        .await
        .expect("an answer within 5 s")
}

// ---- quotes ----------------------------------------------------------------

#[tokio::test]
async fn a_quote_types_every_kind_of_tick_and_keeps_zero_and_negative_values() {
    let (ib, _tws) = connect().await;
    let q = ib.market().quote(&stock("TICKS")).await.unwrap();
    // Delayed ticks fill the live fields, and the data type follows TWS.
    assert_eq!(q.data, MarketData::Delayed);
    assert_eq!(
        (q.bid, q.high, q.low_13_week),
        (Some(150.25), Some(151.5), Some(120.5))
    );
    assert_eq!(q.short_term_volume_3_min, Some(500.0));
    assert_eq!(q.halted, Some(Halt::NotHalted));
    assert_eq!(q.index_future_premium, Some(-1.5));
    assert_eq!(q.shortable, Some(3.0));
    assert_eq!(q.estimated_ipo_midpoint, Some(21.5));
    assert_eq!(
        (q.bid_exchange.as_deref(), q.last_exchange.as_deref()),
        (Some("Q"), Some("N"))
    );
    assert_eq!(q.last_time, Some(utc(2026, 1, 1, 0, 0)));
    let rt = q.rt_volume.expect("RT volume");
    assert_eq!(
        (
            rt.price,
            rt.size,
            rt.total_volume,
            rt.vwap,
            rt.single_market_maker
        ),
        (Some(150.5), Some(100.0), Some(12345.0), Some(150.4), true)
    );
    assert_eq!(rt.time.unwrap().timestamp_millis(), 1767225600123);
    let dividends = q.dividends.expect("dividends");
    assert_eq!(dividends.next_date, NaiveDate::from_ymd_opt(2026, 2, 19));
    assert_eq!(dividends.past_12_months, Some(0.83));
    let ratios = q.fundamental_ratios.expect("ratios");
    assert_eq!(ratios.get("PEEXCLXOR"), Some(&25.5));
    assert!(!ratios.contains_key("NPRICE"), "an unset ratio is left out");
    let efp = q.bid_efp.expect("bid EFP");
    assert_eq!(
        (efp.basis_points, efp.implied_future, efp.hold_days),
        (Some(-0.05), Some(151.2), Some(30))
    );
    assert_eq!(efp.future_last_trade_date.as_deref(), Some("20260320"));
    assert_eq!(
        (
            q.min_tick,
            q.bbo_exchange.as_deref(),
            q.snapshot_permissions
        ),
        (Some(0.01), Some("a6"), Some(3))
    );
}

#[tokio::test]
async fn a_regulatory_snapshot_is_flagged_in_the_request() {
    let (ib, mut tws) = connect().await;
    let options = SnapshotOptions {
        regulatory: true,
        ..Default::default()
    };
    ib.market()
        .quote_with(&stock("AAPL"), &options)
        .await
        .unwrap();
    let req = within(tws.next_request_with_id(1)).await;
    // [.., genericTicks, snapshot, regulatorySnapshot, options]
    assert_eq!(&req[16..19], ["", "1", "1"]);
}

#[tokio::test]
async fn generic_only_turns_the_default_ticks_off() {
    let (ib, mut tws) = connect().await;
    let options = QuoteOptions {
        generic_ticks: vec![GenericTick::FuturesOpenInterest],
        generic_only: true,
        ..Default::default()
    };
    let _quotes = ib.market().stream_with(&stock("AAPL"), &options).unwrap();
    let req = within(tws.next_request_with_id(1)).await;
    assert_eq!(req[16], "mdoff,588");
}

#[tokio::test]
async fn a_cfd_quote_ends_with_the_underlying_to_request() {
    let (ib, _tws) = connect().await;
    let cfd = Contract {
        sec_type: "CFD".into(),
        ..stock("CFD")
    };
    let rerouted = |err: Error| match err {
        Error::MarketDataRerouted {
            con_id, exchange, ..
        } => (con_id, exchange),
        err => panic!("expected a reroute, got {err}"),
    };
    let err = ib.market().quote(&cfd).await.unwrap_err();
    assert!(err.to_string().contains("conId 12087792"), "{err}");
    assert_eq!(rerouted(err), (12087792, "SMART".into()));

    let mut quotes = ib.market().stream(&cfd).unwrap();
    let err = within(quotes.next()).await.unwrap().unwrap_err();
    assert_eq!(rerouted(err), (12087792, "SMART".into()));
    assert!(quotes.next().await.is_none());

    let mut book = ib.market().depth(&cfd, &DepthOptions::default()).unwrap();
    let err = within(book.next()).await.unwrap().unwrap_err();
    assert!(err.to_string().contains("market depth"), "{err}");
    assert_eq!(rerouted(err), (12087792, "SMART".into()));
}

#[tokio::test]
async fn an_option_quote_has_the_model_greeks_and_the_bid_and_ask_vol() {
    let (ib, _tws) = connect().await;
    let q = ib.market().quote(&stock("OPTQ")).await.unwrap();
    let greeks = q.greeks.expect("model greeks");
    assert_eq!(
        (greeks.implied_vol, greeks.delta, greeks.option_price),
        (Some(0.3), Some(0.5), Some(2.5))
    );
    assert_eq!(
        (greeks.gamma, greeks.vega, greeks.theta),
        (Some(0.05), Some(0.12), Some(-0.03))
    );
    assert_eq!(
        (greeks.underlying_price, greeks.dividends_pv),
        (Some(150.0), Some(0.1))
    );
    assert_eq!(
        (q.bid_implied_vol, q.ask_implied_vol),
        (Some(0.29), Some(0.31))
    );
    assert_eq!(q.bbo_exchange.as_deref(), Some("a6"));
}

#[tokio::test]
async fn stream_with_asks_for_generic_ticks_and_fills_their_fields() {
    let (ib, mut tws) = connect().await;
    let options = QuoteOptions {
        generic_ticks: vec![
            GenericTick::OptionVolume,
            GenericTick::Shortable,
            GenericTick::HistoricalVolatility,
            GenericTick::OptionImpliedVolatility,
            GenericTick::TradeCount,
            GenericTick::MarkPrice,
        ],
        ..Default::default()
    };
    let mut quotes = ib.market().stream_with(&stock("GENT"), &options).unwrap();
    let req = within(tws.next_request_with_id(1)).await;
    assert_eq!(req[16], "100,236,104,106,293,232");
    let q = within(quotes.next()).await.unwrap().unwrap();
    assert_eq!((q.call_volume, q.put_volume), (Some(1000.0), Some(800.0)));
    assert_eq!(q.shortable_shares, Some(50000.0));
    assert_eq!((q.historical_vol, q.implied_vol), (Some(0.25), Some(0.3)));
    assert_eq!((q.trade_count, q.mark_price), (Some(12000.0), Some(150.3)));
    assert_eq!(q.futures_open_interest, None);
}

// ---- depth -----------------------------------------------------------------

/// Read books until `done` accepts one.
async fn book_until(
    stream: &mut ibkit::DepthStream,
    done: impl Fn(&OrderBook) -> bool,
) -> OrderBook {
    within(async {
        loop {
            let book = stream.next().await.expect("open stream").unwrap();
            if done(&book) {
                return book;
            }
        }
    })
    .await
}

#[tokio::test]
async fn depth_keeps_the_rows_in_place_and_cancels_with_the_smart_flag() {
    let (ib, mut tws) = connect().await;
    let mut book = ib
        .market()
        .depth(
            &stock("BOOK"),
            &DepthOptions {
                rows: 10,
                smart: true,
                ..Default::default()
            },
        )
        .unwrap();
    let req = within(tws.next_request_with_id(10)).await;
    assert_eq!((req[15].as_str(), req[16].as_str()), ("10", "1"));

    let last = book_until(&mut book, |b| {
        b.bids.get(1).is_some_and(|l| l.size == 150.0)
    })
    .await;
    let bids: Vec<(f64, f64, Option<&str>)> = last
        .bids
        .iter()
        .map(|l| (l.price, l.size, l.exchange.as_deref()))
        .collect();
    assert_eq!(
        bids,
        vec![(150.22, 50.0, Some("IEX")), (150.21, 150.0, Some("NSDQ"))]
    );
    assert_eq!(last.asks.len(), 1);
    assert_eq!(
        (last.asks[0].price, last.asks[0].market_maker.as_deref()),
        (150.5, None)
    );
    assert_eq!(book.latest(), &last);

    drop(book);
    let cancel = within(tws.next_request_with_id(11)).await;
    assert_eq!(
        (cancel[2].as_str(), cancel[3].as_str()),
        (req[2].as_str(), "1")
    );
}

#[tokio::test]
async fn depth_error_317_clears_the_book_and_the_stream_goes_on() {
    let (ib, _tws) = connect().await;
    let mut book = ib
        .market()
        .depth(&stock("RESET"), &DepthOptions::default())
        .unwrap();
    let last = book_until(&mut book, |b| !b.asks.is_empty()).await;
    assert!(last.bids.is_empty(), "{last:?}");
    assert_eq!(
        (last.asks[0].price, last.asks[0].market_maker.clone()),
        (150.5, None)
    );
}

#[tokio::test]
async fn a_refused_depth_stream_ends_with_the_error() {
    let (ib, _tws) = connect().await;
    let mut book = ib
        .market()
        .depth(&stock("NODEPTH"), &DepthOptions::default())
        .unwrap();
    let err = within(book.next()).await.unwrap().unwrap_err();
    assert_eq!(err.code(), Some(309), "{err}");
    assert!(book.next().await.is_none());
}

#[tokio::test]
async fn a_depth_stream_ends_when_the_connection_closes() {
    let (ib, _tws) = connect().await;
    let mut book = ib
        .market()
        .depth(&stock("BOOK"), &DepthOptions::default())
        .unwrap();
    within(book.next()).await.unwrap().unwrap();
    ib.close().await;
    let err = within(async {
        loop {
            if let Err(e) = book.next().await.expect("an error before the end") {
                return e;
            }
        }
    })
    .await;
    assert_eq!(err.kind(), ErrorKind::Connection, "{err}");
}

#[tokio::test]
async fn depth_exchanges_have_no_placeholder_values() {
    let (ib, _tws) = connect().await;
    let exchanges = ib.market().depth_exchanges().await.unwrap();
    assert_eq!(exchanges.len(), 2);
    assert_eq!(
        (
            exchanges[0].exchange.as_str(),
            exchanges[0].service_data_type.as_str(),
            exchanges[0].listing_exchange.as_deref(),
            exchanges[0].agg_group
        ),
        ("ISLAND", "Deep2", None, Some(1))
    );
    assert_eq!(
        (
            exchanges[1].listing_exchange.as_deref(),
            exchanges[1].agg_group
        ),
        (Some("NYSE"), None)
    );
}

// ---- tick by tick ----------------------------------------------------------

#[tokio::test]
async fn ticks_come_typed_in_order_and_cancel_when_dropped() {
    let (ib, mut tws) = connect().await;
    let mut ticks = ib
        .market()
        .ticks(
            &stock("AAPL"),
            TickKind::AllLast,
            &TickOptions {
                ignore_size: true,
                ..Default::default()
            },
        )
        .unwrap();
    let req = within(tws.next_request_with_id(97)).await;
    assert_eq!(&req[14..17], ["AllLast", "0", "1"]);
    let time = DateTime::from_timestamp(1767225600, 0).unwrap();
    assert_eq!(
        within(ticks.next()).await.unwrap().unwrap(),
        Tick::Last {
            time,
            price: 150.5,
            size: 100.0,
            exchange: "ISLAND".into(),
            special_conditions: String::new(),
            past_limit: false,
            unreported: true,
        }
    );
    match within(ticks.next()).await.unwrap().unwrap() {
        Tick::BidAsk {
            bid,
            ask,
            bid_size,
            ask_size,
            ..
        } => assert_eq!((bid, ask, bid_size, ask_size), (150.4, 150.6, 10.0, 20.0)),
        other => panic!("expected a quote, got {other:?}"),
    }
    assert!(matches!(
        within(ticks.next()).await.unwrap().unwrap(),
        Tick::MidPoint { price: 150.5, .. }
    ));
    drop(ticks);
    let cancel = within(tws.next_request_with_id(98)).await;
    assert_eq!(cancel[1], req[1]);
}

#[tokio::test]
async fn a_refused_tick_stream_ends_with_the_error() {
    let (ib, _tws) = connect().await;
    let mut ticks = ib
        .market()
        .ticks(&stock("NOTICKS"), TickKind::BidAsk, &TickOptions::default())
        .unwrap();
    let err = within(ticks.next()).await.unwrap().unwrap_err();
    assert_eq!(err.code(), Some(10190), "{err}");
    assert!(ticks.next().await.is_none());
}

// ---- real time bars --------------------------------------------------------

#[tokio::test]
async fn five_second_bars_stream_and_cancel_when_dropped() {
    let (ib, mut tws) = connect().await;
    let mut bars = ib
        .market()
        .bars(&stock("AAPL"), &RealTimeBarOptions::default())
        .unwrap();
    let req = within(tws.next_request_with_id(50)).await;
    assert_eq!(&req[15..18], ["5", "TRADES", "0"]);
    let bar = within(bars.next()).await.unwrap().unwrap();
    assert_eq!(bar.time, DateTime::from_timestamp(1767225600, 0).unwrap());
    assert_eq!(
        (bar.open, bar.high, bar.low, bar.close),
        (1.0, 2.0, 0.5, 1.5)
    );
    assert_eq!(
        (bar.volume, bar.wap, bar.count),
        (Some(100.0), Some(1.2), Some(10))
    );
    drop(bars);
    let cancel = within(tws.next_request_with_id(51)).await;
    assert_eq!(cancel[2], req[2]);
}

#[tokio::test]
async fn midpoint_bars_have_no_volume() {
    let (ib, mut tws) = connect().await;
    let mut bars = ib
        .market()
        .bars(
            &stock("MIDBARS"),
            &RealTimeBarOptions {
                what_to_show: WhatToShow::Midpoint,
                use_rth: true,
                ..Default::default()
            },
        )
        .unwrap();
    let req = within(tws.next_request_with_id(50)).await;
    assert_eq!(&req[16..18], ["MIDPOINT", "1"]);
    let bar = within(bars.next()).await.unwrap().unwrap();
    assert_eq!(
        (bar.close, bar.volume, bar.wap, bar.count),
        (150.2, None, None, None)
    );
}

#[tokio::test]
async fn five_second_bars_refuse_data_that_tws_does_not_stream() {
    let (ib, _tws) = connect().await;
    let err = ib
        .market()
        .bars(
            &stock("AAPL"),
            &RealTimeBarOptions {
                what_to_show: WhatToShow::BidAsk,
                use_rth: false,
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidArgument, "{err}");
    assert!(err.to_string().contains("Midpoint"), "{err}");
}

#[tokio::test]
async fn bars_subscribe_again_after_a_bust_event() {
    let (ib, mut tws) = connect().await;
    let mut bars = ib
        .market()
        .bars(&stock("BUST"), &RealTimeBarOptions::default())
        .unwrap();
    let bar = within(bars.next()).await.unwrap().unwrap();
    assert_eq!(bar.time, DateTime::from_timestamp(1767225610, 0).unwrap());
    let first = within(tws.next_request_with_id(50)).await;
    within(tws.next_request_with_id(51)).await;
    let again = within(tws.next_request_with_id(50)).await;
    assert_eq!(first[2], again[2], "the same req id");
}

// ---- history ---------------------------------------------------------------

#[tokio::test]
async fn history_bars_build_the_tws_strings_and_give_daily_bars_as_dates() {
    let (ib, mut tws) = connect().await;
    let end = utc(2026, 1, 5, 21, 0);
    let bars = ib
        .history()
        .bars(&stock("AAPL"), Period::Days(2), BarSize::Day)
        .what_to_show(WhatToShow::AdjustedLast)
        .end(Some(end))
        .use_rth(true)
        .await
        .unwrap();
    let req = within(tws.next_request_with_id(20)).await;
    assert_eq!(
        &req[15..22],
        [
            "20260105-21:00:00",
            "1 day",
            "2 D",
            "1",
            "ADJUSTED_LAST",
            "2",
            "0"
        ]
    );
    assert_eq!(bars.len(), 2);
    assert_eq!(bars[0].time, utc(2026, 1, 2, 0, 0));
    assert_eq!(
        bars[1].time.date_naive(),
        NaiveDate::from_ymd_opt(2026, 1, 5).unwrap()
    );
    assert_eq!(
        (bars[0].open, bars[0].high, bars[0].low, bars[0].close),
        (1.0, 2.0, 0.5, 1.5)
    );
    assert_eq!(
        (bars[0].volume, bars[0].wap, bars[0].count),
        (Some(100.0), Some(1.2), Some(10))
    );
}

#[tokio::test]
async fn intraday_bars_have_their_time_and_no_placeholder_values() {
    let (ib, mut tws) = connect().await;
    let bars = ib
        .history()
        .bars(&stock("INTRA"), Period::Seconds(7200), BarSize::Hour1)
        .await
        .unwrap();
    let req = within(tws.next_request_with_id(20)).await;
    assert_eq!(&req[15..20], ["", "1 hour", "7200 S", "0", "TRADES"]);
    assert_eq!(bars[0].time, utc(2026, 1, 1, 0, 0));
    assert_eq!(
        (bars[0].volume, bars[0].wap, bars[0].count),
        (None, None, None)
    );
    assert_eq!(bars[1].volume, Some(1000.0));
}

#[tokio::test]
async fn history_bars_fail_with_the_tws_error() {
    let (ib, _tws) = connect().await;
    let err = ib
        .history()
        .bars(&stock("NOHIST"), Period::Days(1), BarSize::Min1)
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(162), "{err}");
}

#[tokio::test]
async fn a_period_of_zero_is_refused() {
    let (ib, _tws) = connect().await;
    let err = ib
        .history()
        .bars(&stock("AAPL"), Period::Days(0), BarSize::Min1)
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidArgument, "{err}");
}

#[tokio::test]
async fn history_bars_that_time_out_are_cancelled() {
    let (ib, mut tws) = connect_at(178, Duration::from_millis(200)).await;
    let err = ib
        .history()
        .bars(&stock("SLOW"), Period::Days(1), BarSize::Min1)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Timeout { .. }), "{err}");
    let req = within(tws.next_request_with_id(20)).await;
    let cancel = within(tws.next_request_with_id(25)).await;
    assert_eq!(cancel[2], req[1]);
}

#[tokio::test]
async fn history_stream_yields_the_bars_then_the_updates_and_cancels_on_close() {
    let (ib, mut tws) = connect().await;
    let mut bars = ib
        .history()
        .stream(
            &stock("AAPL"),
            Period::Days(2),
            BarSize::Day,
            &BarStreamOptions::default(),
        )
        .unwrap();
    let req = within(tws.next_request_with_id(20)).await;
    assert_eq!((req[15].as_str(), req[21].as_str()), ("", "1"));
    let mut seen = Vec::new();
    for _ in 0..4 {
        let bar = within(bars.next()).await.unwrap().unwrap();
        seen.push((bar.time.date_naive().to_string(), bar.close));
    }
    assert_eq!(
        seen,
        [
            ("2026-01-02".to_string(), 1.5),
            ("2026-01-05".to_string(), 2.0),
            // The update of the current bar replaces it, then a new bar.
            ("2026-01-05".to_string(), 2.2),
            ("2026-01-06".to_string(), 2.3),
        ]
    );
    bars.close();
    assert!(bars.next().await.is_none());
    let cancel = within(tws.next_request_with_id(25)).await;
    assert_eq!(cancel[2], req[1]);
}

#[tokio::test]
async fn a_refused_bar_stream_ends_with_the_error() {
    let (ib, _tws) = connect().await;
    let mut bars = ib
        .history()
        .stream(
            &stock("NOHIST"),
            Period::Days(1),
            BarSize::Min1,
            &BarStreamOptions::default(),
        )
        .unwrap();
    let err = within(bars.next()).await.unwrap().unwrap_err();
    assert_eq!(err.code(), Some(162), "{err}");
    assert!(bars.next().await.is_none());
}

#[tokio::test]
async fn schedule_gives_the_sessions_in_utc() {
    let (ib, mut tws) = connect().await;
    let schedule = ib
        .history()
        .schedule(&stock("SCHED"), Period::Days(2))
        .use_rth(true)
        .await
        .unwrap();
    let req = within(tws.next_request_with_id(20)).await;
    assert_eq!(&req[16..20], ["1 day", "2 D", "1", "SCHEDULE"]);
    assert_eq!(schedule.time_zone, "US/Eastern");
    assert_eq!(schedule.sessions.len(), 2);
    let s = &schedule.sessions[0];
    assert_eq!(s.date, NaiveDate::from_ymd_opt(2026, 1, 2).unwrap());
    assert_eq!(
        (s.start, s.end),
        (utc(2026, 1, 2, 14, 30), utc(2026, 1, 2, 21, 0))
    );
}

#[tokio::test]
async fn earliest_gives_the_time_of_the_first_data() {
    let (ib, mut tws) = connect().await;
    let t = ib
        .history()
        .earliest(&stock("EARLY"), WhatToShow::Midpoint, true)
        .await
        .unwrap();
    assert_eq!(t, DateTime::from_timestamp(345479400, 0).unwrap());
    let req = within(tws.next_request_with_id(87)).await;
    assert_eq!(&req[15..18], ["1", "MIDPOINT", "2"]);
}

#[tokio::test]
async fn a_dropped_earliest_call_is_cancelled() {
    let (ib, mut tws) = connect().await;
    let slow = stock("SLOW");
    let history = ib.history();
    let call = history.earliest(&slow, WhatToShow::Trades, false);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), call)
            .await
            .is_err()
    );
    let req = within(tws.next_request_with_id(87)).await;
    let cancel = within(tws.next_request_with_id(90)).await;
    assert_eq!(cancel[1], req[1]);
}

#[tokio::test]
async fn histogram_counts_trades_per_price() {
    let (ib, mut tws) = connect().await;
    let bins = ib
        .history()
        .histogram(&stock("HISTO"), Period::Days(3), false)
        .await
        .unwrap();
    let req = within(tws.next_request_with_id(88)).await;
    assert_eq!(&req[15..17], ["0", "3 days"]);
    let bins: Vec<(f64, f64)> = bins.iter().map(|b| (b.price, b.count)).collect();
    assert_eq!(bins, [(150.0, 100.0), (150.5, 200.0)]);

    let err = ib
        .history()
        .histogram(&stock("HISTO"), Period::Seconds(60), false)
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidArgument, "{err}");
}

#[tokio::test]
async fn a_histogram_that_times_out_is_cancelled() {
    let (ib, mut tws) = connect_at(178, Duration::from_millis(200)).await;
    let err = ib
        .history()
        .histogram(&stock("SLOW"), Period::Weeks(1), true)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Timeout { .. }), "{err}");
    let req = within(tws.next_request_with_id(88)).await;
    let cancel = within(tws.next_request_with_id(89)).await;
    assert_eq!(cancel[1], req[1]);
}

#[tokio::test]
async fn historical_ticks_are_typed_by_what_to_show() {
    let (ib, mut tws) = connect().await;
    let end = utc(2026, 1, 1, 0, 0);
    let trades = ib
        .history()
        .ticks(&stock("TICKS"), WhatToShow::Trades)
        .end(Some(end))
        .count(2)
        .await
        .unwrap();
    let req = within(tws.next_request_with_id(96)).await;
    assert_eq!(
        &req[15..21],
        ["", "20260101-00:00:00", "2", "TRADES", "0", "0"]
    );
    assert_eq!(trades.len(), 2);
    match &trades[1] {
        Tick::Last {
            price,
            size,
            exchange,
            special_conditions,
            unreported,
            ..
        } => assert_eq!(
            (
                *price,
                *size,
                exchange.as_str(),
                special_conditions.as_str(),
                *unreported
            ),
            (150.6, 50.0, "ARCA", "I", true)
        ),
        other => panic!("expected a trade, got {other:?}"),
    }

    let quotes = ib
        .history()
        .ticks(&stock("TICKS"), WhatToShow::BidAsk)
        .start(Some(end))
        .ignore_size(true)
        .await
        .unwrap();
    let req = within(tws.next_request_with_id(96)).await;
    assert_eq!(
        (req[15].as_str(), req[16].as_str(), req[20].as_str()),
        ("20260101-00:00:00", "", "1")
    );
    assert!(matches!(
        quotes[..],
        [Tick::BidAsk {
            bid: 150.4,
            ask: 150.6,
            bid_past_low: true,
            ..
        }]
    ));

    let mids = ib
        .history()
        .ticks(&stock("TICKS"), WhatToShow::Midpoint)
        .await
        .unwrap();
    assert!(matches!(mids[..], [Tick::MidPoint { price: 150.5, .. }]));
}

#[tokio::test]
async fn historical_ticks_refuse_wrong_inputs() {
    let (ib, _tws) = connect().await;
    let t = Some(utc(2026, 1, 1, 0, 0));
    for request in [
        ib.history().ticks(&stock("TICKS"), WhatToShow::Bid),
        ib.history()
            .ticks(&stock("TICKS"), WhatToShow::Trades)
            .start(t)
            .end(t),
        ib.history()
            .ticks(&stock("TICKS"), WhatToShow::Trades)
            .count(1001),
    ] {
        let err = request.await.unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidArgument, "{err}");
    }
}

// ---- option calculations ---------------------------------------------------

#[tokio::test]
async fn implied_volatility_gives_the_greeks_and_ends_the_calculation() {
    let (ib, mut tws) = connect().await;
    let greeks = ib
        .market()
        .implied_volatility(&stock("OPTC"), 2.5, 150.0, &[])
        .await
        .unwrap();
    assert_eq!(
        (greeks.implied_vol, greeks.delta, greeks.dividends_pv),
        (Some(0.3), Some(0.5), None)
    );
    let req = within(tws.next_request_with_id(54)).await;
    assert_eq!(&req[15..17], ["2.5", "150"]);
    let cancel = within(tws.next_request_with_id(56)).await;
    assert_eq!(cancel[2], req[2]);

    let greeks = ib
        .market()
        .option_price(&stock("OPTC"), 0.3, 150.0, &[])
        .await
        .unwrap();
    assert_eq!(greeks.option_price, Some(2.5));
    let req = within(tws.next_request_with_id(55)).await;
    let cancel = within(tws.next_request_with_id(57)).await;
    assert_eq!(cancel[2], req[2]);
}

#[tokio::test]
async fn option_calculations_that_time_out_are_cancelled() {
    let (ib, mut tws) = connect_at(178, Duration::from_millis(200)).await;
    let err = ib
        .market()
        .implied_volatility(&stock("SLOWCALC"), 2.5, 150.0, &[])
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Timeout { .. }), "{err}");
    let req = within(tws.next_request_with_id(54)).await;
    let cancel = within(tws.next_request_with_id(56)).await;
    assert_eq!(cancel[2], req[2]);

    let err = ib
        .market()
        .option_price(&stock("SLOWCALC"), 0.3, 150.0, &[])
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Timeout { .. }), "{err}");
    let req = within(tws.next_request_with_id(55)).await;
    let cancel = within(tws.next_request_with_id(57)).await;
    assert_eq!(cancel[2], req[2]);
}

#[tokio::test]
async fn implied_volatility_fails_with_the_tws_error() {
    let (ib, _tws) = connect().await;
    let err = ib
        .market()
        .implied_volatility(&stock("NOCALC"), 2.5, 150.0, &[])
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(200), "{err}");
}

// ---- contracts -------------------------------------------------------------

#[tokio::test]
async fn option_chains_resolve_the_underlying_and_sort() {
    let (ib, mut tws) = connect().await;
    let chains = ib
        .contracts()
        .option_chains(&stock("AAPL"), None)
        .await
        .unwrap();
    let req = within(tws.next_request_with_id(78)).await;
    assert_eq!(&req[2..6], ["AAPL", "", "STK", "265598"]);
    assert_eq!(chains.len(), 1);
    let chain = &chains[0];
    assert_eq!(
        (
            chain.exchange.as_str(),
            chain.underlying_con_id,
            chain.multiplier
        ),
        ("SMART", 265598, Some(100.0))
    );
    assert_eq!(
        chain.expirations,
        [
            NaiveDate::from_ymd_opt(2026, 1, 16).unwrap(),
            NaiveDate::from_ymd_opt(2026, 2, 20).unwrap()
        ]
    );
    assert_eq!(chain.strikes, [150.0, 175.0, 200.0]);
}

#[tokio::test]
async fn market_rule_and_smart_components() {
    let (ib, _tws) = connect().await;
    let rule = ib.contracts().market_rule(26).await.unwrap();
    let steps: Vec<(f64, f64)> = rule.iter().map(|p| (p.low_edge, p.increment)).collect();
    assert_eq!(steps, [(0.0, 0.0001), (1.0, 0.01)]);

    let components = ib.contracts().smart_components("a6").await.unwrap();
    let names: Vec<&str> = components.iter().map(|c| c.exchange.as_str()).collect();
    assert_eq!(names, ["NYSE", "ARCA"]);
}

#[tokio::test]
async fn calls_that_time_out_at_server_version_215_send_the_new_cancels() {
    let (ib, mut tws) = connect_at(215, Duration::from_millis(200)).await;
    let err = ib.contracts().details(&stock("AAPL")).await.unwrap_err();
    assert!(matches!(err, Error::Timeout { .. }), "{err}");
    let cancel = within(tws.next_request_with_id(106)).await;
    assert_eq!(cancel[1], "protobuf");

    let err = ib
        .history()
        .ticks(&stock("AAPL"), WhatToShow::Trades)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Timeout { .. }), "{err}");
    let cancel = within(tws.next_request_with_id(107)).await;
    assert_eq!(cancel[1], "protobuf");
}

#[tokio::test]
async fn a_tick_stream_with_history_sends_the_last_ticks_first() {
    let (ib, mut tws) = connect().await;
    let mut ticks = ib
        .market()
        .ticks(
            &stock("HIST"),
            TickKind::Last,
            &TickOptions {
                history_ticks: 2,
                ..Default::default()
            },
        )
        .unwrap();
    let req = within(tws.next_request_with_id(97)).await;
    let n = req.len();
    assert_eq!(&req[n - 3..], ["Last", "2", "0"]);
    let mut prices = Vec::new();
    for _ in 0..3 {
        match within(ticks.next()).await.unwrap().unwrap() {
            Tick::Last { price, .. } => prices.push(price),
            tick => panic!("expected a trade, got {tick:?}"),
        }
    }
    assert_eq!(prices, [150.1, 150.2, 150.5]);
}
