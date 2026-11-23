//! End-to-end tests of the scanner, news, advisor, WSH and display group
//! namespaces of `ibkit::Client` against the fake TWS server.

mod support;

use chrono::{NaiveDate, TimeZone, Utc};
use ibkit::tws::testing::{FakeTws, FakeTwsConfig, Responder};
use ibkit::tws::tws_msg;
use ibkit::{
    AdvisorData, BulletinKind, Client, Contract, DisplayGroupContract, Error, NewsArticle,
    ScannerSubscription, WshFilter,
};
use std::sync::Arc;
use support::{ACCOUNT, WAIT, responder};

async fn connect_with(server_version: i32, responder: Responder) -> (Client, FakeTws) {
    let tws = FakeTws::with(
        FakeTwsConfig {
            server_version,
            next_valid_id: 1000,
            accounts: ACCOUNT.into(),
        },
        responder,
    )
    .await;
    let ib = Client::connect(&format!("127.0.0.1:{}", tws.port()))
        .client_id(1)
        .request_timeout(Some(WAIT))
        .await
        .expect("connect");
    (ib, tws)
}

async fn connect_at(server_version: i32) -> (Client, FakeTws) {
    connect_with(server_version, responder()).await
}

/// The shared responder, except that TWS refuses the requests that carry
/// only a req id: WSH metadata and the display group list.
async fn connect_refusing() -> (Client, FakeTws) {
    let base = responder();
    let refusing: Responder = Arc::new(move |req: &[String]| match req[0].as_str() {
        // REQ_WSH_META_DATA: [100, reqId]; QUERY_DISPLAY_GROUPS: [67, 1, reqId].
        "100" => vec![tws_msg![4, 2, req[1], 10276, "WSH is not allowed", ""]],
        "67" => vec![tws_msg![4, 2, req[2], 10175, "Display groups are off", ""]],
        _ => base(req),
    });
    connect_with(178, refusing).await
}

async fn connect() -> (Client, FakeTws) {
    connect_at(178).await
}

fn top_gainers() -> ScannerSubscription {
    ScannerSubscription {
        instrument: "STK".into(),
        location: "STK.US.MAJOR".into(),
        scan_code: "TOP_PERC_GAIN".into(),
        rows: Some(10),
        price_above: Some(5.0),
        ..Default::default()
    }
}

// ---- advisor --------------------------------------------------------------

#[tokio::test]
async fn advisor_reads_and_replaces_the_xml() {
    let (ib, mut tws) = connect().await;
    let xml = ib.advisor().read(AdvisorData::Aliases).await.unwrap();
    assert_eq!(xml, "<ListOfGroups/>");
    assert_eq!(tws.next_request_with_id(18).await[2], "3");

    let text = ib
        .advisor()
        .replace(AdvisorData::Groups, "<ListOfGroups/>")
        .await
        .unwrap();
    assert_eq!(text, "Groups replaced");
    let replace = tws.next_request_with_id(19).await;
    assert_eq!(
        (replace[2].as_str(), replace[3].as_str()),
        ("1", "<ListOfGroups/>")
    );
}

#[tokio::test]
async fn advisor_replace_fails_with_the_tws_error() {
    let (ib, _tws) = connect().await;
    let err = ib
        .advisor()
        .replace(AdvisorData::Groups, "BAD")
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(10229), "{err}");
}

#[tokio::test]
async fn advisor_refuses_profiles_on_a_tws_without_them() {
    let (ib, _tws) = connect().await;
    let err = ib.advisor().read(AdvisorData::Profiles).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
    assert!(err.to_string().contains("ask for groups"), "{err}");
}

// ---- scanner --------------------------------------------------------------

#[tokio::test]
async fn scanner_parameters_return_the_xml() {
    let (ib, _tws) = connect().await;
    let xml = ib.scanner().parameters().await.unwrap();
    assert_eq!(xml, "<ScanParameterResponse/>");
}

#[tokio::test]
async fn scan_returns_one_result_set_and_cancels() {
    let (ib, mut tws) = connect().await;
    let rows = ib.scanner().scan(&top_gainers()).await.unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.rank, 0);
    assert_eq!(row.contract_details.contract.symbol, "AAPL");
    assert_eq!(row.contract_details.contract.con_id, 265598);
    assert_eq!((row.distance.as_deref(), row.legs.as_deref()), (None, None));

    let req = tws.next_request_with_id(22).await;
    // rows, instrument, location, scan code, price above.
    assert_eq!(
        &req[2..7],
        ["10", "STK", "STK.US.MAJOR", "TOP_PERC_GAIN", "5"]
    );
    let cancel = tws.next_request_with_id(23).await;
    assert_eq!(cancel[2], req[1], "the cancel names the scan's req id");
}

#[tokio::test]
async fn scan_fails_with_the_tws_error() {
    let sub = ScannerSubscription {
        scan_code: "BAD".into(),
        ..top_gainers()
    };
    let (ib, _tws) = connect().await;
    let err = ib.scanner().scan(&sub).await.unwrap_err();
    assert_eq!(err.code(), Some(162), "{err}");

    let mut stream = ib.scanner().stream(&sub).unwrap();
    let err = tokio::time::timeout(WAIT, stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(err.code(), Some(162), "{err}");
    assert!(stream.next().await.is_none());
}

#[tokio::test]
async fn a_scan_stream_yields_each_result_set_and_close_cancels() {
    let (ib, mut tws) = connect().await;
    let mut stream = ib.scanner().stream(&top_gainers()).unwrap();
    let first = tokio::time::timeout(WAIT, stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(first[0].contract_details.contract.symbol, "AAPL");

    let req_id = tws.next_request_with_id(22).await[1].clone();
    tws.send(tws_msg![
        20, 3, req_id, 1, 0, 272093, "MSFT", "STK", "", 0, "", "SMART", "USD", "MSFT", "NMS",
        "NMS", "1.5", "", "", ""
    ]);
    let second = tokio::time::timeout(WAIT, stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(second[0].contract_details.contract.symbol, "MSFT");
    assert_eq!(second[0].distance.as_deref(), Some("1.5"));

    stream.close();
    let cancel = tws.next_request_with_id(23).await;
    assert_eq!(cancel[2], req_id);
    assert!(stream.next().await.is_none());
}

#[tokio::test]
async fn a_dropped_scan_stream_cancels() {
    let (ib, mut tws) = connect().await;
    let stream = ib.scanner().stream(&top_gainers()).unwrap();
    let req_id = tws.next_request_with_id(22).await[1].clone();
    drop(stream);
    assert_eq!(tws.next_request_with_id(23).await[2], req_id);
}

// ---- news -----------------------------------------------------------------

#[tokio::test]
async fn news_lists_the_providers() {
    let (ib, _tws) = connect().await;
    let providers = ib.news().providers().await.unwrap();
    let codes: Vec<&str> = providers.iter().map(|p| p.code.as_str()).collect();
    assert_eq!(codes, ["BRFG", "BZ"]);
    assert_eq!(providers[1].name, "Benzinga Pro");
}

#[tokio::test]
async fn news_article_is_text_or_binary() {
    let (ib, _tws) = connect().await;
    let text = ib.news().article("BRFG", "BRFG$1", &[]).await.unwrap();
    assert_eq!(
        text,
        NewsArticle::Text {
            text: "<p>Apple beats</p>".into()
        }
    );
    let pdf = ib.news().article("BRFG", "PDF", &[]).await.unwrap();
    assert_eq!(
        pdf,
        NewsArticle::Binary {
            base64: "JVBERi0xLjQ=".into()
        }
    );
    let err = ib.news().article("BRFG", "MISSING", &[]).await.unwrap_err();
    assert_eq!(err.code(), Some(10172), "{err}");
}

#[tokio::test]
async fn news_headlines_are_typed_and_the_range_is_sent_in_the_tws_format() {
    let (ib, mut tws) = connect().await;
    let start = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
    let headlines = ib
        .news()
        .headlines(265598, &["BRFG", "BZ"], Some(start), None, 10, &[])
        .await
        .unwrap();
    assert_eq!(headlines.len(), 2);
    assert_eq!(
        headlines[0].time,
        Utc.with_ymd_and_hms(2026, 1, 2, 15, 4, 5).unwrap()
    );
    assert_eq!(
        (
            headlines[0].provider.as_str(),
            headlines[0].article_id.as_str(),
            headlines[0].headline.as_str()
        ),
        ("BRFG", "BRFG$1", "Apple beats")
    );

    let req = tws.next_request_with_id(86).await;
    assert_eq!(
        &req[2..7],
        ["265598", "BRFG+BZ", "2026-01-01 00:00:00.0", "", "10"]
    );

    let err = ib
        .news()
        .headlines(1, &["BRFG"], None, None, 10, &[])
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(10276), "{err}");
}

#[tokio::test]
async fn bulletins_stream_typed_bulletins_and_close_or_drop_cancels() {
    let (ib, mut tws) = connect().await;
    let mut bulletins = ib.news().bulletins(true).unwrap();
    assert_eq!(tws.next_request_with_id(12).await[2], "1");
    let first = tokio::time::timeout(WAIT, bulletins.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        (first.id, first.kind, first.exchange.as_str()),
        (7, BulletinKind::ExchangeUnavailable, "NYSE")
    );
    assert_eq!(first.message, "Trading on NYSE is halted");
    let second = tokio::time::timeout(WAIT, bulletins.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(second.kind, BulletinKind::ExchangeAvailable);

    let err = ib.news().bulletins(false).unwrap_err();
    assert!(err.to_string().contains("already open"), "{err}");

    bulletins.close();
    tws.next_request_with_id(13).await;
    assert!(bulletins.next().await.is_none());

    let reopened = ib.news().bulletins(false).unwrap();
    drop(reopened);
    tws.next_request_with_id(13).await;
}

#[tokio::test]
async fn a_bulletin_stream_ends_when_the_connection_closes() {
    let (ib, _tws) = connect().await;
    let mut bulletins = ib.news().bulletins(false).unwrap();
    ib.close().await;
    let end = loop {
        match tokio::time::timeout(WAIT, bulletins.next()).await.unwrap() {
            Some(Ok(_)) => continue,
            other => break other,
        }
    };
    assert!(matches!(end, Some(Err(Error::Disconnected(_)))), "{end:?}");
    assert!(bulletins.next().await.is_none());
}

// ---- Wall Street Horizon --------------------------------------------------

#[tokio::test]
async fn wsh_meta_returns_the_json_and_cancels() {
    let (ib, mut tws) = connect().await;
    let meta = ib.wsh().meta().await.unwrap();
    assert_eq!(meta, serde_json::json!({"event_types": []}));
    let req_id = tws.next_request_with_id(100).await[1].clone();
    assert_eq!(tws.next_request_with_id(101).await[1], req_id);
}

#[tokio::test]
async fn wsh_events_send_the_filter_and_return_one_value_per_event() {
    let (ib, mut tws) = connect().await;
    let filter = WshFilter {
        fill_watchlist: true,
        start: NaiveDate::from_ymd_opt(2026, 1, 2),
        limit: Some(5),
        ..WshFilter::filter(serde_json::json!({"watchlist": ["8314"]}))
    };
    let events = ib.wsh().events(&filter).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[1]["event_type"], "wshe_div");

    let req = tws.next_request_with_id(102).await;
    assert_eq!(
        &req[2..10],
        [
            "2147483647",
            r#"{"watchlist":["8314"]}"#,
            "1",
            "0",
            "0",
            "20260102",
            "",
            "5"
        ]
    );
    assert_eq!(tws.next_request_with_id(103).await[1], req[1]);

    let err = ib.wsh().events(&WshFilter::contract(1)).await.unwrap_err();
    assert_eq!(err.code(), Some(10276), "{err}");
}

#[tokio::test]
async fn wsh_refuses_fields_that_the_server_version_cannot_send() {
    let (ib, _tws) = connect_at(172).await;
    let dated = WshFilter {
        end: NaiveDate::from_ymd_opt(2026, 1, 2),
        ..WshFilter::contract(8314)
    };
    let err = ib.wsh().events(&dated).await.unwrap_err();
    assert!(err.to_string().contains("173"), "{err}");
    let events = ib.wsh().events(&WshFilter::contract(8314)).await.unwrap();
    assert_eq!(events.len(), 2);

    let (ib, _tws) = connect_at(170).await;
    let filtered = WshFilter::filter(serde_json::json!({"watchlist": ["8314"]}));
    let err = ib.wsh().events(&filtered).await.unwrap_err();
    assert!(err.to_string().contains("171"), "{err}");

    let (ib, _tws) = connect_at(160).await;
    let err = ib.wsh().meta().await.unwrap_err();
    assert!(err.to_string().contains("161"), "{err}");
}

// ---- display groups -------------------------------------------------------

#[tokio::test]
async fn display_groups_list_the_group_ids() {
    let (ib, _tws) = connect().await;
    assert_eq!(ib.display_groups().list().await.unwrap(), [4, 1, 2]);
}

#[tokio::test]
async fn a_display_group_stream_follows_and_sets_the_contract() {
    let (ib, mut tws) = connect().await;
    let mut group = ib.display_groups().subscribe(4).unwrap();
    let current = tokio::time::timeout(WAIT, group.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        current,
        DisplayGroupContract::Contract {
            con_id: 8314,
            exchange: "SMART".into()
        }
    );
    let req_id = tws.next_request_with_id(68).await[2].clone();

    // The user picks another contract in TWS, then clears the group.
    tws.send(tws_msg![68, 1, req_id, "combo"]);
    tws.send(tws_msg![68, 1, req_id, "none"]);
    let mut seen = Vec::new();
    for _ in 0..2 {
        seen.push(
            tokio::time::timeout(WAIT, group.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
        );
    }
    assert_eq!(
        seen,
        [DisplayGroupContract::Combo, DisplayGroupContract::Empty]
    );

    let arca = DisplayGroupContract::Contract {
        con_id: 8314,
        exchange: "ARCA".into(),
    };
    assert_eq!(
        serde_json::to_value(&arca).unwrap(),
        serde_json::json!({"type": "contract", "conId": 8314, "exchange": "ARCA"})
    );
    // A handle sets the contract while another task waits on the stream.
    let handle = group.handle();
    let reader = tokio::spawn(async move {
        let echoed = tokio::time::timeout(WAIT, group.next()).await;
        (group, echoed)
    });
    handle.update(&arca).unwrap();
    let update = tws.next_request_with_id(69).await;
    assert_eq!(
        (update[2].as_str(), update[3].as_str()),
        (req_id.as_str(), "8314@ARCA")
    );
    let (mut group, echoed) = reader.await.unwrap();
    assert_eq!(echoed.unwrap().unwrap().unwrap(), arca);
    let err = group.update(&DisplayGroupContract::Combo).unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");

    group.close();
    assert_eq!(tws.next_request_with_id(70).await[2], req_id);
    assert!(group.next().await.is_none());
    let err = handle.update(&arca).unwrap_err();
    assert!(
        err.to_string().contains("subscribe to the group again"),
        "{err}"
    );

    let dropped = ib.display_groups().subscribe(1).unwrap();
    let req_id = tws.next_request_with_id(68).await[2].clone();
    drop(dropped);
    assert_eq!(tws.next_request_with_id(70).await[2], req_id);
}

#[tokio::test]
async fn wsh_meta_and_display_group_list_fail_with_the_tws_error() {
    let (ib, _tws) = connect_refusing().await;
    let err = ib.wsh().meta().await.unwrap_err();
    assert_eq!(err.code(), Some(10276), "{err}");
    let err = ib.display_groups().list().await.unwrap_err();
    assert_eq!(err.code(), Some(10175), "{err}");
}

#[tokio::test]
async fn a_refused_display_group_stream_ends_with_the_error() {
    let (ib, _tws) = connect().await;
    let mut group = ib.display_groups().subscribe(9).unwrap();
    let err = tokio::time::timeout(WAIT, group.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(err.code(), Some(10175), "{err}");
    assert!(group.next().await.is_none());
}

#[test]
fn input_types_read_camel_case_json_with_defaults() {
    let filter: ibkit::ExecutionFilter = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(filter.dates.is_empty());
    let events: ibkit::WshEvents =
        serde_json::from_value(serde_json::json!({"type": "contract", "conId": 8314})).unwrap();
    assert_eq!(events, ibkit::WshEvents::Contract { con_id: 8314 });
}

#[tokio::test]
async fn news_ticks_stream_typed_headlines_of_one_provider() {
    let (ib, mut tws) = connect_at(178).await;
    let mut news = ib
        .news()
        .ticks(&Contract::stock("NEWSFEED", "SMART", "USD"), Some("BRFG"))
        .unwrap();
    let req = tws.next_request_with_id(1).await;
    assert_eq!(&req[16..18], ["mdoff,292:BRFG", "0"]);
    let headline = tokio::time::timeout(WAIT, news.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        headline.time,
        Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap()
    );
    assert_eq!(
        (
            headline.provider.as_str(),
            headline.article_id.as_str(),
            headline.headline.as_str(),
            headline.extra_data.as_deref()
        ),
        ("BRFG", "BRFG$1", "Apple beats", Some("A:800015:L:en"))
    );
    drop(news);
    let cancel = tws.next_request_with_id(2).await;
    assert_eq!(cancel[2], req[2], "the cancel names the request");
}
