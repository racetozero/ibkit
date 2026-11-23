//! A fake TWS server that answers like TWS at server version 178, shared by
//! the test files. Request fields are indexed as the encoder writes them
//! (message id first).
#![allow(dead_code)]

use ibkit::tws::tws_msg;
use std::sync::Arc;
use std::time::Duration;

pub const MAX: &str = "1.7976931348623157e308";
pub const ACCOUNT: &str = "DU123456";
pub const WAIT: Duration = Duration::from_secs(5);

/// OPEN_ORDER fields at server version 178 (same order as ib_async's decoder).
pub fn open_order(
    order_id: &str,
    symbol: &str,
    status: &str,
    what_if: bool,
    init_margin_change: &str,
) -> Vec<String> {
    let mut f = tws_msg![
        5, order_id, 265598, symbol, "STK", "", 0, "", "", "SMART", "USD", symbol, "NMS", "BUY",
        100, "LMT", 150, "", "DAY", "", ACCOUNT, "O", 0, "", 1, 777, 0, 0, 0, "", ""
    ];
    f.extend(tws_msg!["", "", "", "", "", "", "", "", 0, "", -1]);
    f.extend(tws_msg![
        0, "", "", "", "", "", 0, 0, 0, 0, "", 0, 0, 0, "", 0, 0
    ]);
    f.extend(tws_msg![
        "", 0, "", "", 0, 0, "", "", "", "", "", 0, 0, 0, "", "", "", "", 0, "", "", 0, 0, ""
    ]);
    f.extend(tws_msg![
        0,
        u8::from(what_if),
        status,
        "",
        "",
        "",
        init_margin_change,
        "",
        "",
        "",
        "",
        "",
        1.5,
        "",
        "",
        "USD",
        ""
    ]);
    f.extend(tws_msg![
        0, 0, 0, "", MAX, MAX, MAX, MAX, MAX, MAX, 0, "", "", "", MAX, 0, 0, 0, 0, "", "", 0, "",
        "", "", "", ""
    ]);
    f
}

pub fn order_status(
    order_id: &str,
    status: &str,
    filled: f64,
    remaining: f64,
    avg: f64,
) -> Vec<String> {
    tws_msg![
        3, order_id, status, filled, remaining, avg, 777, 0, avg, 1, "", 0
    ]
}

// --- account, orders and connection ---

/// The account whose updates include a portfolio.
pub const PORTFOLIO_ACCOUNT: &str = "DU777";

/// COMPLETED_ORDER fields at server version 178: an AAPL order, filled at
/// `completed_time`.
pub fn completed_order(completed_time: &str) -> Vec<String> {
    let mut f = tws_msg![
        101, 265598, "AAPL", "STK", "", 0, "", "", "SMART", "USD", "AAPL", "NMS", "BUY", 100,
        "LMT", 150.5, "", "DAY", "", ACCOUNT, "O", 0, "ref", 1234567890, 0, 0, 0, ""
    ];
    f.extend(tws_msg!["", "", "", "", "", "", "", "", 0, "", -1]);
    f.extend(tws_msg!["", "", "", "", "", "", 0, 0, "", 0, 0]);
    f.extend(tws_msg!["", 0, "", "", 0, 0, "", ""]);
    f.extend(tws_msg!["", 0, 0, 0, "", "", "", ""]);
    f.extend(tws_msg!["", "", 0, 0, "", 0, "Filled", 0, 0, 0]);
    f.extend(tws_msg![
        "",
        "",
        "",
        0,
        0,
        "",
        100,
        0,
        0,
        "",
        0,
        0,
        0,
        completed_time,
        "Filled Size: 100"
    ]);
    f.extend(tws_msg!["", "", "", "", ""]);
    f
}

/// EXECUTION_DATA fields at server version 178.
pub fn execution(req_id: &str, exec_id: &str, side: &str, shares: f64) -> Vec<String> {
    tws_msg![
        11,
        req_id,
        0,
        265598,
        "AAPL",
        "STK",
        "",
        0,
        "",
        "",
        "ISLAND",
        "USD",
        "AAPL",
        "NMS",
        exec_id,
        "20260102 10:00:00",
        ACCOUNT,
        "ISLAND",
        side,
        shares,
        150,
        778,
        1,
        0,
        shares,
        150,
        "",
        "",
        "",
        "",
        1,
        0
    ]
}

/// Answers of the account, orders and connection requests; `None` leaves
/// the request to the shared answers below.
fn account_orders_connection(req: &[String]) -> Option<Vec<Vec<String>>> {
    let id: i32 = req[0].parse().unwrap();
    let at = |i: usize| req.get(i).cloned().unwrap_or_default();
    Some(match id {
        // VERIFY_REQUEST [65, 1, apiName, apiVersion] and VERIFY_MESSAGE [66, 1, apiData].
        65 => vec![tws_msg![65, 1, format!("challenge:{}", at(2))]],
        66 if at(2) == "signed:challenge:ibkit-test" => vec![tws_msg![66, 1, "true", ""]],
        66 => vec![tws_msg![66, 1, "false", "the signature is not valid"]],
        // VERIFY_AND_AUTH_REQUEST [72, 1, apiName, apiVersion, opaqueIsvKey] and
        // VERIFY_AND_AUTH_MESSAGE [73, 1, apiData, xyzResponse].
        72 => vec![tws_msg![69, 1, format!("challenge:{}", at(4)), "xyz"]],
        73 if at(3) == "xyz-answer" => vec![tws_msg![70, 1, "true", ""]],
        73 => vec![tws_msg![70, 1, "false", "the xyz answer is not valid"]],
        // REQ_ACCOUNT_SUMMARY [62, 1, reqId, group, tags].
        62 if at(3) == "NoSuchGroup" => vec![tws_msg![
            4,
            2,
            at(2),
            321,
            "Error validating request.-'bA' : cause - Invalid account group",
            ""
        ]],
        // A summary that changes after its end.
        62 if at(3) == "LIVE" => vec![
            tws_msg![63, 1, at(2), ACCOUNT, "NetLiquidation", "100000", "USD"],
            tws_msg![64, 1, at(2)],
            tws_msg![63, 1, at(2), ACCOUNT, "NetLiquidation", "100250.5", "USD"],
        ],
        // REQ_AUTO_OPEN_ORDERS [15, 1, bind]: TWS binds a manual order.
        15 if at(2) == "1" => vec![tws_msg![100, 1234567890i64, 0, -5]],
        // REQ_ACCOUNT_DATA [6, 2, subscribe, account].
        6 if at(3) == PORTFOLIO_ACCOUNT && at(2) == "1" => vec![
            tws_msg![6, 2, "NetLiquidation", "250000.5", "USD", PORTFOLIO_ACCOUNT],
            tws_msg![6, 2, "AccountType", "INDIVIDUAL", "", PORTFOLIO_ACCOUNT],
            tws_msg![
                7,
                8,
                8314,
                "IBM",
                "STK",
                "",
                0,
                "",
                "",
                "NYSE",
                "USD",
                "IBM",
                "IBM",
                10,
                125.5,
                1255,
                120.5,
                50,
                MAX,
                PORTFOLIO_ACCOUNT
            ],
            tws_msg![54, 1, PORTFOLIO_ACCOUNT],
            tws_msg![8, 1, "15:30"],
        ],
        6 if at(3) == PORTFOLIO_ACCOUNT => vec![],
        // REQ_POSITIONS_MULTI [74, 1, reqId, account, modelCode].
        74 => vec![
            tws_msg![
                71,
                1,
                at(2),
                ACCOUNT,
                8314,
                "IBM",
                "STK",
                "",
                0,
                "",
                "",
                "NYSE",
                "USD",
                "IBM",
                "IBM",
                10,
                120.5,
                at(4)
            ],
            tws_msg![72, 1, at(2)],
        ],
        // REQ_PNL [92, reqId, account, modelCode].
        92 if at(3) == "PARTIAL" => vec![tws_msg![94, at(1), 10.5, MAX, MAX]],
        92 if at(3) == "REFUSED" => vec![tws_msg![
            4,
            2,
            at(1),
            321,
            "Error validating request.-'bA' : cause - Invalid model code",
            ""
        ]],
        // REQ_PNL_SINGLE [94, reqId, account, modelCode, conId].
        94 => vec![tws_msg![95, at(1), 10, 1.5, 2.5, MAX, 1255]],
        // REQ_EXECUTIONS [7, 3, reqId, clientId, account, time, symbol, ...]: an
        // opening fill without realized P&L and a closing one with it.
        7 if at(6) == "EXEC" => vec![
            execution(&at(2), "x1", "BOT", 100.0),
            tws_msg![59, 1, "x1", 1.0, "USD", MAX, MAX, ""],
            execution(&at(2), "x2", "SLD", 100.0),
            tws_msg![59, 1, "x2", 1.0, "USD", 12.5, MAX, ""],
            tws_msg![55, 1, at(2)],
        ],
        // REQ_COMPLETED_ORDERS [99, apiOnly].
        99 if at(1) == "1" => vec![
            completed_order("20260102 10:00:00 America/New_York"),
            tws_msg![102],
        ],
        // REQ_ALL_OPEN_ORDERS: an order of client id 7.
        16 => {
            let mut other = open_order("2001", "OTHER", "Submitted", false, "");
            other[24] = "7".into(); // clientId
            other[25] = "888".into(); // permId
            vec![other, tws_msg![53, 1]]
        }
        // PLACE_ORDER of a what-if order that TWS refuses.
        3 if at(3) == "NOMARGIN" => vec![tws_msg![
            4,
            2,
            at(1),
            201,
            "Order rejected - reason: insufficient margin",
            ""
        ]],
        // REQ_SOFT_DOLLAR_TIERS [79, reqId].
        79 => vec![tws_msg![77, at(1), 1, "TierA", "1", "Tier A"]],
        // REQ_FAMILY_CODES [80, 1].
        80 => vec![tws_msg![78, 1, ACCOUNT, "F1"]],
        // REQ_USER_INFO [104, reqId].
        104 => vec![tws_msg![107, at(1), "brand-1"]],
        // REQ_CURRENT_TIME_IN_MILLIS [105].
        105 => vec![tws_msg![109, 1767225600123i64]],
        _ => return None,
    })
}

// --- end account, orders and connection ---

pub fn responder() -> ibkit::tws::testing::Responder {
    Arc::new(|req: &[String]| {
        let id: i32 = req[0].parse().unwrap();
        let at = |i: usize| req.get(i).cloned().unwrap_or_default();
        // --- market ---
        if let Some(answer) = market(req) {
            return answer;
        }
        // --- market ---
        if let Some(out) = account_orders_connection(req) {
            return out;
        }
        match id {
            // --- services: scanner, news, advisor, WSH, display groups ---
            // REQUEST_FA: [18, 1, faDataType].
            18 => vec![tws_msg![16, 1, at(2), "<ListOfGroups/>"]],
            // REPLACE_FA: [19, 1, faDataType, xml, reqId].
            19 if at(3) == "BAD" => vec![tws_msg![
                4,
                2,
                at(4),
                10229,
                "The FA configuration XML is not valid",
                ""
            ]],
            19 => vec![tws_msg![103, at(4), "Groups replaced"]],
            24 => vec![tws_msg![19, 1, "<ScanParameterResponse/>"]],
            // REQ_SCANNER_SUBSCRIPTION: [22, reqId, rows, instrument, location, scanCode, ...].
            22 if at(5) == "BAD" => vec![tws_msg![
                4,
                2,
                at(1),
                162,
                "Historical Market Data Service error message:Scanner filter is invalid",
                ""
            ]],
            85 => vec![tws_msg![
                85,
                2,
                "BRFG",
                "Briefing.com General Market Columns",
                "BZ",
                "Benzinga Pro"
            ]],
            // REQ_NEWS_ARTICLE: [84, reqId, provider, articleId, options].
            84 => match at(3).as_str() {
                "PDF" => vec![tws_msg![83, at(1), 1, "JVBERi0xLjQ="]],
                "MISSING" => vec![tws_msg![
                    4,
                    2,
                    at(1),
                    10172,
                    "Failed to request news article",
                    ""
                ]],
                _ => vec![tws_msg![83, at(1), 0, "<p>Apple beats</p>"]],
            },
            // REQ_HISTORICAL_NEWS: [86, reqId, conId, providers, start, end, max, options].
            86 if at(2) == "1" => {
                vec![tws_msg![4, 2, at(1), 10276, "News feed is not allowed", ""]]
            }
            86 => vec![
                tws_msg![
                    86,
                    at(1),
                    "2026-01-02 15:04:05.0",
                    "BRFG",
                    "BRFG$1",
                    "Apple beats"
                ],
                tws_msg![
                    86,
                    at(1),
                    "2026-01-01 09:30:00.0",
                    "BZ",
                    "BZ$2",
                    "Apple opens"
                ],
                tws_msg![87, at(1), 0],
            ],
            12 => vec![
                tws_msg![14, 1, 7, 2, "Trading on NYSE is halted", "NYSE"],
                tws_msg![14, 1, 8, 3, "Trading on NYSE resumed", "NYSE"],
            ],
            100 => vec![tws_msg![104, at(1), r#"{"event_types":[]}"#]],
            // REQ_WSH_EVENT_DATA at 178: [102, reqId, conId, filter, watchlist, portfolio,
            // competitors, start, end, limit].
            102 if at(2) == "1" => vec![tws_msg![4, 2, at(1), 10276, "WSH is not allowed", ""]],
            102 => vec![tws_msg![
                105,
                at(1),
                r#"[{"event_type":"wshe_ed"},{"event_type":"wshe_div"}]"#
            ]],
            // QUERY_DISPLAY_GROUPS: [67, 1, reqId].
            67 => vec![tws_msg![67, 1, at(2), "4|1|2"]],
            // SUBSCRIBE_TO_GROUP_EVENTS: [68, 1, reqId, groupId].
            68 if at(3) == "9" => vec![tws_msg![4, 2, at(2), 10175, "Invalid display group", ""]],
            68 => vec![tws_msg![68, 1, at(2), "8314@SMART"]],
            // UPDATE_DISPLAY_GROUP: [69, 1, reqId, contractInfo]; TWS echoes the new contract.
            69 => vec![tws_msg![68, 1, at(2), at(3)]],
            // --- services ---
            61 => vec![
                tws_msg![
                    61, 3, ACCOUNT, 8314, "IBM", "STK", "", 0, "", "", "NYSE", "USD", "IBM", "IBM",
                    10, 120.5
                ],
                tws_msg![62, 1],
            ],
            5 => vec![tws_msg![53, 1]],
            99 => vec![tws_msg![102]],
            6 => vec![
                tws_msg![6, 2, "NetLiquidation", "100000", "USD", ACCOUNT],
                tws_msg![54, 1, ACCOUNT],
            ],
            76 => vec![
                tws_msg![73, 1, at(2), ACCOUNT, "", "CashBalance", "5000", "USD"],
                tws_msg![74, 1, at(2)],
            ],
            7 => vec![tws_msg![55, 1, at(2)]],
            9 => {
                let r = at(2);
                if at(4) == "XYZ" {
                    vec![tws_msg![
                        4,
                        2,
                        r,
                        200,
                        "No security definition has been found for the request",
                        ""
                    ]]
                } else {
                    let details = tws_msg![
                        10,
                        r,
                        "AAPL",
                        "STK",
                        "",
                        0,
                        "",
                        "SMART",
                        "USD",
                        "AAPL",
                        "NMS",
                        "NMS",
                        265598,
                        0.01,
                        1,
                        "LMT",
                        "SMART,NASDAQ",
                        1,
                        0,
                        "APPLE INC",
                        "NASDAQ",
                        "",
                        "Technology",
                        "",
                        "",
                        "US/Eastern",
                        "",
                        "",
                        "",
                        "",
                        0,
                        1,
                        "AAPL",
                        "",
                        "26",
                        "",
                        "COMMON",
                        0.0001,
                        0.0001,
                        100
                    ];
                    // AMB matches two listings: the second has conId 265599.
                    let mut out = vec![details.clone()];
                    if at(4) == "AMB" {
                        out.push(
                            details
                                .into_iter()
                                .map(|f| if f == "265598" { "265599".into() } else { f })
                                .collect(),
                        );
                    }
                    out.push(tws_msg![52, 1, r]);
                    out
                }
            }
            // PLACE_ORDER: [3, orderId, conId, symbol, ...]. The symbol picks the scenario.
            3 => {
                let oid = at(1);
                match at(3).as_str() {
                    "MSFT" => vec![
                        open_order(&oid, "MSFT", "Submitted", false, ""),
                        order_status(&oid, "Submitted", 0.0, 100.0, 0.0),
                    ],
                    "WARN" => vec![
                        tws_msg![
                            4,
                            2,
                            oid,
                            399,
                            "Order message: your order will not be placed at the exchange until trading starts",
                            ""
                        ],
                        open_order(&oid, "WARN", "Submitted", false, ""),
                        order_status(&oid, "Submitted", 0.0, 100.0, 0.0),
                    ],
                    "REJ" => vec![tws_msg![
                        4,
                        2,
                        oid,
                        201,
                        "Order rejected - reason: no trading permissions",
                        ""
                    ]],
                    "NOACCT" => vec![tws_msg![
                        4,
                        2,
                        oid,
                        321,
                        "Error validating request.-'bW' : cause - The account code is required for this operation",
                        r#"{"rejectReason":"account"}"#
                    ]],
                    "HELD" => vec![
                        open_order(&oid, "HELD", "PreSubmitted", false, ""),
                        tws_msg![3, oid, "PreSubmitted", 0, 100, 0, 777, 0, 0, 1, "locate", 0],
                    ],
                    "WHATIF" => vec![open_order(&oid, "WHATIF", "PreSubmitted", true, "2500.5")],
                    _ => vec![
                        open_order(&oid, "AAPL", "Submitted", false, ""),
                        order_status(&oid, "Submitted", 0.0, 100.0, 0.0),
                        tws_msg![
                            11,
                            -1,
                            oid,
                            265598,
                            "AAPL",
                            "STK",
                            "",
                            0,
                            "",
                            "",
                            "ISLAND",
                            "USD",
                            "AAPL",
                            "NMS",
                            "e1",
                            "20260102 10:00:00",
                            ACCOUNT,
                            "ISLAND",
                            "BOT",
                            100,
                            150,
                            777,
                            1,
                            0,
                            100,
                            150,
                            "",
                            "",
                            "",
                            "",
                            1,
                            0
                        ],
                        order_status(&oid, "Filled", 100.0, 0.0, 150.0),
                        tws_msg![59, 1, "e1", 1.0, "USD", MAX, MAX, ""],
                    ],
                }
            }
            // CANCEL_ORDER at 178: [4, 1, orderId, manualCancelTime].
            4 => vec![order_status(&at(2), "Cancelled", 0.0, 100.0, 0.0)],
            20 => {
                let r = at(1);
                let mut out = vec![tws_msg![
                    17, r, "a", "b", 2, "20260102", 1, 2, 0.5, 1.5, 100, 1.2, 10, "20260105", 1.5,
                    2.5, 1, 2, 200, 1.8, 20
                ]];
                if req[req.len() - 2] == "1" {
                    out.push(tws_msg![90, r, 21, "20260105", 1.5, 2.2, 2.6, 1, 1.9, 210]);
                    out.push(tws_msg![90, r, 1, "20260106", 2.2, 2.3, 2.4, 2.1, 2.25, 10]);
                }
                out
            }
            // REQ_MKT_DATA: [1, 11, reqId, contract x12, deltaNeutral, genericTicks, snapshot, ...].
            1 => {
                let r = at(2);
                if at(4) == "NOPERM" {
                    return vec![tws_msg![
                        4,
                        2,
                        r,
                        354,
                        "Requested market data is not subscribed.",
                        ""
                    ]];
                }
                let mut out = vec![
                    tws_msg![1, 6, r, 1, 150.25, 300, 1],
                    tws_msg![1, 6, r, 2, 150.5, 200, 1],
                    tws_msg![1, 6, r, 4, 150.4, 5, 0],
                    tws_msg![2, 6, r, 8, 12345],
                ];
                if at(17) == "1" {
                    out.push(tws_msg![57, 1, r]);
                }
                out
            }
            10 => {
                let r = at(2);
                vec![
                    tws_msg![13, 1, r, 0, "NSDQ", 0, 1, 150.25, 300, 0],
                    tws_msg![13, 1, r, 1, "ARCA", 0, 1, 150.2, 100, 0],
                    tws_msg![13, 1, r, 0, "NSDQ", 0, 0, 150.5, 200, 0],
                    tws_msg![13, 1, r, 1, "ARCA", 2, 1, 150.2, 0, 0],
                ]
            }
            97 => {
                let r = at(1);
                vec![
                    tws_msg![99, r, 2, 1767225600, 150.5, 100, 2, "ISLAND", ""],
                    tws_msg![99, r, 3, 1767225601, 150.4, 150.6, 10, 20, 0],
                    tws_msg![99, r, 4, 1767225602, 150.5],
                ]
            }
            50 => vec![tws_msg![
                50,
                3,
                at(2),
                1767225600,
                1,
                2,
                0.5,
                1.5,
                100,
                1.2,
                10
            ]],
            92 => vec![tws_msg![94, at(1), 10.5, 20.5, 30.5]],
            22 => vec![tws_msg![
                20,
                3,
                at(1),
                1,
                0,
                265598,
                "AAPL",
                "STK",
                "",
                0,
                "",
                "SMART",
                "USD",
                "AAPL",
                "NMS",
                "NMS",
                "",
                "",
                "",
                ""
            ]],
            62 => vec![
                tws_msg![63, 1, at(2), ACCOUNT, "NetLiquidation", "100000", "USD"],
                tws_msg![64, 1, at(2)],
            ],
            49 => vec![tws_msg![49, 1, 1767225600]],
            _ => vec![],
        }
    })
}

// --- market ---
/// Answers for market data, history and contract reference data. The
/// symbol picks the scenario; `None` leaves the request to `responder`.
fn market(req: &[String]) -> Option<Vec<Vec<String>>> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUSTED: AtomicBool = AtomicBool::new(false);
    let id: i32 = req[0].parse().unwrap();
    let at = |i: usize| req.get(i).cloned().unwrap_or_default();
    let error = |r: String, code: i32, message: &str| tws_msg![4, 2, r, code, message, ""];
    // Requests with a version field have the symbol at 4, others at 3.
    Some(match (id, at(3).as_str(), at(4).as_str()) {
        // REQ_MKT_DATA: an option with model, bid and ask computations.
        (1, _, "OPTQ") => {
            let r = at(2);
            let mut out = vec![
                tws_msg![1, 6, r, 1, 2.4, 10, 1],
                tws_msg![1, 6, r, 2, 2.6, 12, 1],
                tws_msg![21, r, 10, 0, 0.29, 0.49, 2.4, 0, 0.05, 0.1, -0.02, 150],
                tws_msg![21, r, 11, 0, 0.31, 0.51, 2.6, 0, 0.05, 0.1, -0.02, 150],
                tws_msg![21, r, 13, 0, 0.3, 0.5, 2.5, 0.1, 0.05, 0.12, -0.03, 150],
                tws_msg![81, r, 0.01, "a6", 3],
            ];
            if at(17) == "1" {
                out.push(tws_msg![57, 1, r]);
            }
            out
        }
        // REQ_MKT_DATA with generic ticks.
        (1, _, "GENT") => {
            let r = at(2);
            vec![
                tws_msg![1, 6, r, 1, 150.25, 300, 1],
                tws_msg![2, 6, r, 29, 1000],
                tws_msg![2, 6, r, 30, 800],
                tws_msg![2, 6, r, 89, 50000],
                tws_msg![45, 6, r, 23, 0.25],
                tws_msg![45, 6, r, 24, 0.3],
                tws_msg![45, 6, r, 54, 12000],
                tws_msg![1, 6, r, 37, 150.3, 0, 0],
            ]
        }
        // REQ_MKT_DATA: ticks of every kind for the typed Quote fields, as
        // delayed data.
        (1, _, "TICKS") => {
            let r = at(2);
            let mut out = vec![
                tws_msg![58, 1, r, 3],
                tws_msg![81, r, 0.01, "a6", 3],
                tws_msg![1, 6, r, 66, 150.25, 300, 1],
                tws_msg![1, 6, r, 72, 151.5, 0, 0],
                tws_msg![1, 6, r, 15, 120.5, 0, 0],
                tws_msg![2, 6, r, 63, 500],
                tws_msg![45, 6, r, 49, 0],
                tws_msg![45, 6, r, 31, -1.5],
                tws_msg![45, 6, r, 46, 3],
                tws_msg![45, 6, r, 101, 21.5],
                tws_msg![46, 6, r, 32, "Q"],
                tws_msg![46, 6, r, 84, "N"],
                tws_msg![46, 6, r, 45, "1767225600"],
                tws_msg![46, 6, r, 48, "150.5;100;1767225600123;12345;150.4;true"],
                tws_msg![46, 6, r, 59, "0.83,0.92,20260219,0.23"],
                tws_msg![46, 6, r, 47, "PEEXCLXOR=25.5;NPRICE=-99999.99;"],
                tws_msg![47, 6, r, 38, -0.05, "-5.0", 151.2, 30, "20260320", 0.1, 0.5],
            ];
            if at(17) == "1" {
                out.push(tws_msg![57, 1, r]);
            }
            out
        }
        // REQ_MKT_DATA and REQ_MKT_DEPTH of a CFD: TWS points to the underlying.
        (1, _, "CFD") => vec![tws_msg![91, at(2), 12087792, "SMART"]],
        (10, _, "CFD") => vec![tws_msg![92, at(2), 12087792, "SMART"]],
        // REQ_MKT_DATA for news headlines.
        (1, _, "NEWSFEED") => vec![tws_msg![
            84,
            at(2),
            1767225600000i64,
            "BRFG",
            "BRFG$1",
            "Apple beats",
            "A:800015:L:en"
        ]],
        // REQ_TICK_BY_TICK_DATA [97, reqId, contract, tickType, numberOfTicks,
        // ignoreSize] with history: the last trades first, then a live one.
        (97, "HIST", _) => {
            let r = at(1);
            vec![
                tws_msg![
                    98, r, 2, 1767225500, 0, 150.1, 10, "ISLAND", "", 1767225501, 2, 150.2, 20,
                    "ARCA", "", 1
                ],
                tws_msg![99, r, 1, 1767225600, 150.5, 100, 0, "ISLAND", ""],
            ]
        }
        // REQ_MKT_DEPTH: inserts and a delete move the rows below them.
        (10, _, "BOOK") => {
            let r = at(2);
            vec![
                tws_msg![13, 1, r, 0, "NSDQ", 0, 1, 150.2, 100, 1],
                tws_msg![13, 1, r, 0, "ARCA", 0, 1, 150.25, 300, 1],
                tws_msg![13, 1, r, 0, "NSDQ", 0, 0, 150.5, 200, 1],
                tws_msg![13, 1, r, 1, "IEX", 0, 1, 150.22, 50, 1],
                tws_msg![13, 1, r, 0, "", 2, 1, 150.25, 0, 1],
                tws_msg![13, 1, r, 1, "NSDQ", 1, 1, 150.21, 150, 1],
            ]
        }
        // REQ_MKT_DEPTH: level 1 depth, reset by error 317.
        (10, _, "RESET") => {
            let r = at(2);
            vec![
                tws_msg![12, 1, r, 0, 0, 1, 150.2, 100],
                error(
                    r.clone(),
                    317,
                    "Market depth data has been RESET. Please empty deep book contents before applying any new entries.",
                ),
                tws_msg![12, 1, r, 0, 0, 0, 150.5, 200],
            ]
        }
        (10, _, "NODEPTH") => vec![error(
            at(2),
            309,
            "Max number (3) of market depth requests has been reached",
        )],
        // REQ_MKT_DEPTH_EXCHANGES.
        (82, _, _) => vec![tws_msg![
            80, 2, "ISLAND", "STK", "", "Deep2", 1, "ARCA", "STK", "NYSE", "Deep", ""
        ]],
        // REQ_TICK_BY_TICK_DATA.
        (97, "NOTICKS", _) => vec![error(
            at(1),
            10190,
            "Max number of tick-by-tick requests has been reached.",
        )],
        // REQ_REAL_TIME_BARS.
        (50, _, "MIDBARS") => vec![tws_msg![
            50,
            3,
            at(2),
            1767225605,
            150.1,
            150.3,
            150.0,
            150.2,
            -1,
            -1,
            -1
        ]],
        // A bust event: TWS asks to subscribe again.
        (50, _, "BUST") if !BUSTED.swap(true, Ordering::SeqCst) => vec![error(
            at(2),
            10225,
            "Bust event occurred, current subscription is deactivated. Please resubscribe real-time bars immediately.",
        )],
        (50, _, "BUST") => vec![tws_msg![
            50,
            3,
            at(2),
            1767225610,
            1,
            2,
            0.5,
            1.5,
            100,
            1.2,
            10
        ]],
        // Requests that TWS does not answer, for timeouts and drops.
        (20 | 87 | 88 | 96, "SLOW", _) => vec![],
        // REQ_HISTORICAL_DATA: intraday bars as epoch seconds.
        (20, "INTRA", _) => vec![tws_msg![
            17,
            at(1),
            "s",
            "e",
            2,
            1767225600,
            150.1,
            150.3,
            150.0,
            150.2,
            -1,
            -1,
            -1,
            1767229200,
            150.2,
            150.6,
            150.1,
            150.5,
            1000,
            150.4,
            12
        ]],
        // REQ_HISTORICAL_DATA with whatToShow SCHEDULE.
        (20, "SCHED", _) => vec![tws_msg![
            106,
            at(1),
            "20260102-09:30:00",
            "20260105-16:00:00",
            "US/Eastern",
            2,
            "20260102-09:30:00",
            "20260102-16:00:00",
            "20260102",
            "20260105-09:30:00",
            "20260105-16:00:00",
            "20260105"
        ]],
        (20, "NOHIST", _) => vec![error(
            at(1),
            162,
            "Historical Market Data Service error message:HMDS query returned no data",
        )],
        // REQ_HEAD_TIMESTAMP.
        (87, "EARLY", _) => vec![tws_msg![88, at(1), 345479400]],
        // REQ_HISTOGRAM_DATA.
        (88, "HISTO", _) => vec![tws_msg![89, at(1), 2, 150.0, 100, 150.5, 200]],
        // REQ_HISTORICAL_TICKS: the answer follows whatToShow.
        (96, "TICKS", _) => {
            let r = at(1);
            vec![match at(18).as_str() {
                "TRADES" => tws_msg![
                    98, r, 2, 1767225600, 0, 150.5, 100, "ISLAND", "", 1767225601, 2, 150.6, 50,
                    "ARCA", "I", 1
                ],
                "BID_ASK" => tws_msg![97, r, 1, 1767225600, 2, 150.4, 150.6, 10, 20, 1],
                _ => tws_msg![96, r, 1, 1767225600, 0, 150.5, 0, 1],
            }]
        }
        // REQ_CALC_IMPLIED_VOLAT and REQ_CALC_OPTION_PRICE.
        (54 | 55, _, "OPTC") => vec![tws_msg![
            21,
            at(2),
            53,
            0,
            0.3,
            0.5,
            2.5,
            -1,
            0.05,
            0.12,
            -0.03,
            150
        ]],
        (54, _, "NOCALC") => vec![error(at(2), 200, "No security definition has been found")],
        // REQ_SEC_DEF_OPT_PARAMS: [78, reqId, symbol, futFopExchange, secType, conId].
        (78, _, _) => vec![
            tws_msg![
                75,
                at(1),
                "SMART",
                at(5),
                "AAPL",
                "100",
                2,
                "20260220",
                "20260116",
                3,
                200,
                150,
                175
            ],
            tws_msg![76, at(1)],
        ],
        // REQ_MARKET_RULE.
        (91, _, _) => vec![tws_msg![93, at(1), 2, 0, 0.0001, 1, 0.01]],
        // REQ_SMART_COMPONENTS.
        (83, _, _) => vec![tws_msg![82, at(1), 2, 0, "NYSE", "N", 1, "ARCA", "P"]],
        _ => return None,
    })
}
// --- market ---
