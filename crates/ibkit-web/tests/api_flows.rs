//! The hand-written flows of `ibkit_web::Client` and the behavior that the
//! generated table test does not show: answer decoding, rate limits,
//! authentication per route and the wire names of an order.

mod support;

use ibkit_web::api::models;
use ibkit_web::{Client, Document, WebConfig, WebError, WsAuth};
use serde_json::json;
use std::time::{Duration, Instant};

fn order() -> models::SingleOrderSubmissionRequest {
    models::SingleOrderSubmissionRequest {
        conid: 265598,
        order_type: "LMT".into(),
        price: Some(150.0),
        side: models::SingleOrderSubmissionRequestSide::from("BUY"),
        tif: models::SingleOrderSubmissionRequestTif::from("DAY"),
        quantity: 10.0,
        c_oid: Some("my-1".into()),
        outside_rth: Some(true),
        manual_indicator: Some(false),
        ext_operator: Some("algo1".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn place_confirmed_answers_each_question_and_returns_the_orders() {
    let (root, mut seen) = support::server_seq(vec![
        (
            "application/json",
            r#"[{"id":"q1","message":["Price exceeds the 3% constraint."]}]"#,
        ),
        (
            "application/json",
            r#"[{"id":"q2","message":["Are you sure?"],"messageIds":["o163"]}]"#,
        ),
        (
            "application/json",
            r#"[{"order_id":"1234","order_status":"Submitted"}]"#,
        ),
    ])
    .await;
    let client = support::gateway(&root);
    let placed = client
        .orders()
        .place_confirmed("DU1", &[order()], 5)
        .await
        .unwrap();
    assert_eq!(placed[0].order_id.as_deref(), Some("1234"));
    assert_eq!(placed[0].order_status.as_deref(), Some("Submitted"));

    let place = support::next(&mut seen).await;
    assert_eq!(place.path, "/v1/api/iserver/account/DU1/orders");
    // The wire names of IBKR's order schema, not snake_case.
    let ticket = &place.json()["orders"][0];
    assert_eq!(ticket["conid"], 265598);
    assert_eq!(ticket["orderType"], "LMT");
    assert_eq!(ticket["cOID"], "my-1");
    assert_eq!(ticket["outsideRTH"], true);
    assert_eq!(ticket["manualIndicator"], false);
    assert_eq!(ticket["extOperator"], "algo1");
    assert!(
        ticket.get("acctId").is_none(),
        "absent fields are left out: {ticket}"
    );
    for id in ["q1", "q2"] {
        let reply = support::next(&mut seen).await;
        assert_eq!(reply.path, format!("/v1/api/iserver/reply/{id}"));
        assert_eq!(reply.json(), json!({"confirmed": true}));
    }
}

#[tokio::test]
async fn place_confirmed_stops_after_the_reply_limit_and_reports_rejections() {
    let (root, _seen) = support::server(r#"[{"id":"q1","message":["Confirm?"]}]"#).await;
    let err = support::gateway(&root)
        .orders()
        .place_confirmed("DU1", &[order()], 2)
        .await
        .unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("after 2 replies") && text.contains("Confirm?"),
        "{text}"
    );
    assert!(
        text.contains("suppress replies"),
        "the error says how to fix it: {text}"
    );

    let (root, _seen) =
        support::server(r#"{"error":"Order rejected: no trading permissions"}"#).await;
    let err = support::gateway(&root)
        .orders()
        .place_confirmed("DU1", &[order()], 2)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, WebError::Order(m) if m.contains("no trading permissions")),
        "{err}"
    );
    assert_eq!(err.kind(), ibkit_tws::ErrorKind::Request);
}

#[tokio::test]
async fn answers_decode_leniently_and_keep_unlisted_fields() {
    let (root, _seen) = support::server(
        r#"{"authenticated":"true","connected":1,"competing":false,"message":"","fail":"","newField":{"a":1}}"#,
    )
    .await;
    let status = support::gateway(&root).session().status().await.unwrap();
    assert_eq!(status.authenticated, Some(true));
    assert_eq!(status.connected, Some(true));
    assert_eq!(status.extra["newField"], json!({"a": 1}));

    let ticket: models::SingleOrderSubmissionRequest = serde_json::from_value(json!({
        "conid": "265598", "orderType": "LMT", "side": "SSHORT", "tif": "DAY", "quantity": "10"
    }))
    .unwrap();
    assert_eq!(ticket.conid, 265598);
    assert_eq!(ticket.quantity, 10.0);
    assert_eq!(
        ticket.side,
        models::SingleOrderSubmissionRequestSide::Other("SSHORT".into())
    );
    assert_eq!(ticket.side.to_string(), "SSHORT");
}

#[tokio::test]
async fn an_answer_that_does_not_match_its_type_names_the_request_and_the_type() {
    let (root, _seen) = support::server(r#"{"authenticated":"perhaps"}"#).await;
    let err = support::gateway(&root)
        .session()
        .status()
        .await
        .unwrap_err();
    let text = err.to_string();
    assert!(matches!(err, WebError::Decode { .. }), "{err:?}");
    assert!(
        text.contains("POST") && text.contains("/v1/api/iserver/auth/status"),
        "{text}"
    );
    assert!(
        text.contains("BrokerageSessionStatus") && text.contains("perhaps"),
        "{text}"
    );
    assert!(
        text.contains("raw request"),
        "the error says how to get the raw JSON: {text}"
    );
}

#[tokio::test]
async fn generated_methods_keep_ibkrs_rate_limits() {
    // POST iserver/scanner/run: one request per second.
    let (root, mut seen) = support::server("{}").await;
    let client = Client::new(WebConfig {
        base_url: format!("{root}/v1/api"),
        ..Default::default()
    })
    .unwrap();
    let body = models::IserverScannerRunRequest::default();
    let start = Instant::now();
    client.scanner().run(&body).await.unwrap();
    client.scanner().run(&body).await.unwrap();
    assert!(
        start.elapsed() >= Duration::from_millis(900),
        "{:?}",
        start.elapsed()
    );
    for _ in 0..2 {
        assert_eq!(
            support::next(&mut seen).await.path,
            "/v1/api/iserver/scanner/run"
        );
    }
}

#[tokio::test]
async fn oauth2_init_opens_the_brokerage_session_with_the_bearer_token() {
    let (client, mut seen) = support::oauth2().await;
    let status = client.auth().oauth2_init(false).await.unwrap();
    assert_eq!(status.extra["access_token"], "acc-1");

    let sso = support::next(&mut seen).await;
    assert_eq!(sso.path, "/gw/api/v1/sso-sessions");
    assert_eq!(sso.json(), json!({"ip": "1.2.3.4", "credential": "user1"}));
    let init = support::next(&mut seen).await;
    assert_eq!(init.path, "/v1/api/iserver/auth/ssodh/init");
    assert_eq!(init.header("authorization"), Some("Bearer acc-1"));
    assert_eq!(init.json(), json!({"publish": true, "compete": false}));
}

#[tokio::test]
async fn gw_and_compliance_routes_sign_as_ibkr_requires() {
    let (client, mut seen) = support::oauth2().await;
    let _ = client.account_management().status("U123").await;
    let get = support::next(&mut seen).await;
    assert_eq!(get.path, "/gw/api/v1/accounts/U123/status");
    assert_eq!(get.header("authorization"), Some("Bearer acc-1"));

    let _ = client
        .compliance()
        .verify_csv(
            "F100",
            &json!({"userName": "u", "requestId": "r1", "payload": "QQ=="}),
        )
        .await;
    let post = support::next(&mut seen).await;
    assert_eq!(post.path, "/gw/api/v1/restrictions/verify");
    let bearer = post
        .header("authorization")
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap();
    assert_eq!(support::jwt_claims(bearer)["accountId"], "F100");
    assert_eq!(post.header("content-type"), Some("text/plain"));
    assert_eq!(
        post.json(),
        json!({"userName": "u", "requestId": "r1", "payload": "QQ=="})
    );
}

#[tokio::test]
async fn gw_requests_reuse_the_access_token_and_sign_bodies_for_60_seconds() {
    let (root, mut seen) = support::server(r#"{"access_token":"acc-1","expires_in":600}"#).await;
    let mut cfg = ibkit_web::OAuth2Config::new(
        "client",
        "kid",
        "user1",
        support::private_key_pem(),
        "1.2.3.4",
    );
    cfg.auth_url = root.clone();
    cfg.scope = "accounts.read bank-instructions.write".into();
    let client = Client::new(WebConfig {
        base_url: format!("{root}/v1/api"),
        pacing: false,
        ..WebConfig::oauth2(cfg)
    })
    .unwrap();
    let _ = client.account_management().status("U123").await;
    let _ = client
        .banking()
        .manage_bank_instruction(
            models::BankingManageBankInstructionInstructionType::AchInstruction,
            &models::BankingManageBankInstructionInstruction::default(),
        )
        .await;

    // One token request, with the configured scope, for both requests.
    let token = tokio::time::timeout(Duration::from_secs(5), seen.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(token.path, "/oauth2/api/v1/token");
    assert_eq!(
        token.json()["scope"],
        "accounts.read bank-instructions.write"
    );
    let get = tokio::time::timeout(Duration::from_secs(5), seen.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(get.path, "/gw/api/v1/accounts/U123/status");
    let post = tokio::time::timeout(Duration::from_secs(5), seen.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(post.path, "/gw/api/v1/bank-instructions");
    assert_eq!(post.header("authorization"), Some("Bearer acc-1"));
    let claims = support::jwt_claims(&String::from_utf8_lossy(&post.body));
    assert_eq!(claims["iss"], "client");
    assert_eq!(
        claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
        60
    );
}

#[tokio::test]
async fn files_come_back_as_bytes() {
    // The first answer is the OAuth 2.0 access token, the second the file.
    let (root, _seen) = support::server_seq(vec![
        (
            "application/json",
            r#"{"access_token":"acc-1","expires_in":600}"#,
        ),
        ("application/pdf", "%PDF-1.7"),
    ])
    .await;
    let mut cfg =
        ibkit_web::OAuth2Config::new("c", "k", "u", support::private_key_pem(), "1.2.3.4");
    cfg.auth_url = root;
    let client = Client::new(WebConfig::oauth2(cfg)).unwrap();
    let doc = client
        .reports()
        .statement(&Default::default())
        .await
        .unwrap();
    assert_eq!(
        doc,
        Document::File {
            content_type: "application/pdf".into(),
            bytes: b"%PDF-1.7".to_vec()
        }
    );
}

#[tokio::test]
async fn keep_alive_tickles_until_dropped() {
    let (root, mut seen) = support::server("{}").await;
    let client = support::gateway(&root);
    assert!(client.session().keep_alive(Duration::ZERO).is_err());
    let guard = client
        .session()
        .keep_alive(Duration::from_millis(50))
        .unwrap();
    for _ in 0..2 {
        let req = support::next(&mut seen).await;
        assert_eq!(
            (req.method.as_str(), req.path.as_str()),
            ("POST", "/v1/api/tickle")
        );
    }
    drop(guard);
    tokio::time::sleep(Duration::from_millis(100)).await;
    while seen.try_recv().is_ok() {}
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        seen.try_recv().is_err(),
        "no tickle after the guard is dropped"
    );
}

#[tokio::test]
// tungstenite fixes the error type of the handshake callback.
#[allow(clippy::result_large_err)]
async fn stream_sends_the_session_from_tickle_to_the_websocket() {
    use futures_util::SinkExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_tungstenite::tungstenite::Message;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        // First the tickle request, then the WebSocket upgrade.
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = sock.read(&mut buf).await.unwrap();
        tx.send(
            String::from_utf8_lossy(&buf[..n])
                .lines()
                .next()
                .unwrap()
                .to_string(),
        )
        .unwrap();
        let body = r#"{"session":"abc123"}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(resp.as_bytes()).await.unwrap();
        let (sock, _) = listener.accept().await.unwrap();
        let tx2 = tx.clone();
        let mut ws = tokio_tungstenite::accept_hdr_async(
            sock,
            move |req: &tokio_tungstenite::tungstenite::handshake::server::Request, resp| {
                let cookie = req
                    .headers()
                    .get("cookie")
                    .map(|v| v.to_str().unwrap().to_string());
                tx2.send(format!(
                    "{} cookie={}",
                    req.uri().path(),
                    cookie.unwrap_or_default()
                ))
                .unwrap();
                Ok(resp)
            },
        )
        .await
        .unwrap();
        ws.send(Message::Text(
            r#"{"topic":"system","success":"user1"}"#.into(),
        ))
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
    });
    let client = support::gateway(&root);
    let options = WsAuth {
        heartbeat: None,
        renew_market_data: None,
        ..Default::default()
    };
    let _ws = client.stream(options).await.unwrap();
    assert_eq!(rx.recv().await.unwrap(), "POST /v1/api/tickle HTTP/1.1");
    let upgrade = rx.recv().await.unwrap();
    assert!(upgrade.starts_with("/v1/api/ws cookie="), "{upgrade}");
    assert!(upgrade.contains("api=abc123"), "{upgrade}");

    let bad = Client::new(WebConfig {
        base_url: "localhost:5000/v1/api".into(),
        ..Default::default()
    })
    .unwrap();
    let err = bad
        .stream(WsAuth {
            session: Some("s".into()),
            ..Default::default()
        })
        .await
        .err()
        .expect("a base URL without http:// fails");
    assert!(err.to_string().contains("not http:// or https://"), "{err}");
}

#[tokio::test]
async fn regulatory_snapshot_and_raw_requests_reach_the_session_path() {
    let (client, mut seen) = support::session().await;
    client.market().regulatory_snapshot(265598).await.unwrap();
    let req = support::next(&mut seen).await;
    assert_eq!(req.path, "/v1/api/md/regsnapshot");
    assert_eq!(req.query, vec![("conid".to_string(), "265598".to_string())]);

    client
        .request(
            ibkit_web::client::Method::GET,
            "iserver/accounts",
            &[],
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        support::next(&mut seen).await.path,
        "/v1/api/iserver/accounts"
    );
}
