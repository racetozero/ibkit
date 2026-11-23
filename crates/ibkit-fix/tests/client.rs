//! End-to-end tests of `ibkit_fix::Client` against a fake IB acceptor over TCP.

use ibkit_fix::tags::{self, msg_type};
use ibkit_fix::*;
use ibkit_tws::types::{Contract, Order};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const WAIT: Duration = Duration::from_secs(5);

/// IB's side of the session: accepts each connection with an acceptor
/// session and hands the client's messages to the test, which answers.
struct FakeIb {
    addr: String,
    events: mpsc::UnboundedReceiver<FixEvent>,
    handle: Arc<Mutex<Option<FixHandle>>>,
}

impl FakeIb {
    /// `store`: the acceptor's sequence file; `None` keeps them in memory.
    async fn start(store: Option<PathBuf>) -> FakeIb {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let (tx, events) = mpsc::unbounded_channel();
        let handle = Arc::new(Mutex::new(None));
        let current = handle.clone();
        tokio::spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let store: Box<dyn SeqStore> = match &store {
                    Some(path) => Box::new(FileStore(path.clone())),
                    None => Box::new(MemoryStore::default()),
                };
                let (h, mut session) = run(sock, SessionConfig::acceptor("IB", "CLIENT"), store);
                *current.lock().unwrap() = Some(h);
                while let Some(e) = session.recv().await {
                    if tx.send(e).is_err() {
                        return;
                    }
                }
            }
        });
        FakeIb {
            addr,
            events,
            handle,
        }
    }

    /// The next application message from the client.
    async fn next(&mut self) -> Message {
        let wait = async {
            loop {
                if let FixEvent::App(m) = self.events.recv().await.expect("the fake IB runs") {
                    return m;
                }
            }
        };
        tokio::time::timeout(WAIT, wait)
            .await
            .expect("a message from the client within 5 s")
    }

    fn send(&self, m: Message) {
        let handle = self.handle.lock().unwrap();
        handle.as_ref().expect("a connection").send(m).unwrap();
    }

    /// Drop the connection (the session task ends with its last handle).
    async fn drop_connection(&mut self) {
        self.handle.lock().unwrap().take();
        let wait =
            async { while !matches!(self.events.recv().await, Some(FixEvent::Disconnected(_))) {} };
        tokio::time::timeout(WAIT, wait)
            .await
            .expect("the connection closes within 5 s");
    }
}

async fn connect(ib: &FakeIb) -> Client {
    Client::connect(&ib.addr)
        .sender_comp_id("CLIENT")
        .account("U1")
        .request_timeout(Some(WAIT))
        .await
        .expect("logon")
}

fn aapl() -> Contract {
    Contract {
        primary_exchange: "NASDAQ".into(),
        ..Contract::stock("AAPL", "SMART", "USD")
    }
}

/// An ExecutionReport for `cl_ord_id` with ExecType 150 and OrdStatus 39.
fn report(cl_ord_id: &str, exec_type: &str, ord_status: &str, cum: f64, leaves: f64) -> Message {
    let mut m = Message::new(msg_type::EXECUTION_REPORT);
    m.push(tags::ORDER_ID, "IB1")
        .push(tags::CL_ORD_ID, cl_ord_id)
        .push(tags::EXEC_ID, "0")
        .push(tags::EXEC_TRANS_TYPE, 0)
        .push(tags::EXEC_TYPE, exec_type)
        .push(tags::ORD_STATUS, ord_status)
        .push(tags::SYMBOL, "AAPL")
        .push(tags::SIDE, 1)
        .push(tags::ORDER_QTY, 100)
        .push_f64(tags::CUM_QTY, cum)
        .push_f64(tags::LEAVES_QTY, leaves)
        .push(tags::AVG_PX, 0)
        .push(tags::LAST_SHARES, 0)
        .push(tags::LAST_PX, 0);
    m
}

fn fill(cl_ord_id: &str, exec_id: &str, shares: f64, price: f64, cum: f64, avg: f64) -> Message {
    let done = cum >= 100.0;
    let mut m = report(
        cl_ord_id,
        if done { "2" } else { "1" },
        if done { "2" } else { "1" },
        cum,
        100.0 - cum,
    );
    m.set(tags::EXEC_ID, exec_id)
        .set(tags::LAST_SHARES, shares)
        .set(tags::LAST_PX, price)
        .set(tags::AVG_PX, avg)
        .push(tags::LAST_MKT, "NASDAQ");
    m
}

fn get(m: &Message, tag: u32) -> &str {
    m.get(tag).unwrap_or("")
}

async fn within<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, f)
        .await
        .expect("done within 5 s")
}

#[tokio::test]
async fn a_placed_order_fills_and_is_done() {
    let mut ib = FakeIb::start(None).await;
    let fix = connect(&ib).await;
    assert!(fix.is_connected());
    let trade = fix
        .orders()
        .place(&aapl(), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    assert_eq!(trade.status(), TradeStatus::PendingSubmit);

    let d = ib.next().await;
    assert_eq!(d.msg_type, msg_type::NEW_ORDER_SINGLE);
    assert_eq!(
        (
            get(&d, 1),
            get(&d, 54),
            get(&d, 38),
            get(&d, 40),
            get(&d, 44)
        ),
        ("U1", "1", "100", "2", "150"),
        "account, side, quantity, type and price"
    );
    let id = get(&d, tags::CL_ORD_ID).to_string();
    assert_eq!(trade.cl_ord_id(), id);

    ib.send(report(&id, "0", "0", 0.0, 100.0));
    let mut e1 = fill(&id, "E1", 40.0, 150.0, 40.0, 150.0);
    e1.push(tags::TRANSACT_TIME, "20260105-14:30:00");
    ib.send(e1);
    let mut e2 = fill(&id, "E2", 60.0, 150.5, 100.0, 150.3);
    e2.push(tags::TRANSACT_TIME, "20260105-14:30:01.250");
    ib.send(e2);
    assert_eq!(within(trade.done()).await.unwrap(), TradeStatus::Filled);
    assert_eq!((trade.filled(), trade.remaining()), (100.0, 0.0));
    assert_eq!(trade.avg_fill_price(), Some(150.3));
    assert_eq!(trade.order_id(), "IB1");
    let fills: Vec<(String, f64, f64, i64)> = trade
        .fills()
        .into_iter()
        .map(|f| (f.exec_id, f.shares, f.price, f.time.timestamp_millis()))
        .collect();
    assert_eq!(
        fills,
        [
            ("E1".into(), 40.0, 150.0, 1_767_623_400_000),
            ("E2".into(), 60.0, 150.5, 1_767_623_401_250)
        ]
    );

    // Taken after the order is done, the updates replay its history and end.
    let mut updates = trade.updates();
    let mut seen = Vec::new();
    while let Some(u) = within(updates.next()).await {
        seen.push(match u {
            TradeUpdate::Status { status } => format!("{status:?}"),
            TradeUpdate::Fill { fill } => fill.exec_id,
            other => panic!("unexpected {other:?}"),
        });
    }
    assert_eq!(seen, ["Submitted", "E1", "E2", "Filled"]);
    assert!(fix.orders().open().is_empty());
}

#[tokio::test]
async fn a_rejected_order_fails_done_with_ibs_reason() {
    let mut ib = FakeIb::start(None).await;
    let fix = connect(&ib).await;
    let trade = fix
        .orders()
        .place(&aapl(), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    let id = get(&ib.next().await, tags::CL_ORD_ID).to_string();
    let mut rejected = report(&id, "8", "8", 0.0, 0.0);
    rejected
        .push(tags::ORD_REJ_REASON, 1)
        .push(tags::TEXT, "Unknown contract");
    ib.send(rejected);
    match within(trade.done()).await.unwrap_err() {
        Error::OrderRejected {
            cl_ord_id,
            code,
            message,
        } => assert_eq!(
            (cl_ord_id, code, message.as_str()),
            (id, 1, "Unknown contract")
        ),
        e => panic!("expected OrderRejected, got {e}"),
    }
    assert_eq!(trade.status(), TradeStatus::Cancelled);
}

fn cancel_reject(cl_ord_id: &str, orig: &str, response_to: u32, text: &str) -> Message {
    let mut m = Message::new(msg_type::ORDER_CANCEL_REJECT);
    m.push(tags::ORDER_ID, "IB1")
        .push(tags::CL_ORD_ID, cl_ord_id)
        .push(tags::ORIG_CL_ORD_ID, orig)
        .push(tags::ORD_STATUS, 0)
        .push(tags::CXL_REJ_REASON, 0)
        .push(tags::CXL_REJ_RESPONSE_TO, response_to)
        .push(tags::TEXT, text);
    m
}

#[tokio::test]
async fn modify_chains_cl_ord_ids_and_cancel_rejects_fail_the_call() {
    let mut ib = FakeIb::start(None).await;
    let fix = connect(&ib).await;
    let trade = fix
        .orders()
        .place(&aapl(), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    let first = get(&ib.next().await, tags::CL_ORD_ID).to_string();
    ib.send(report(&first, "0", "0", 0.0, 100.0));

    // An accepted modify moves the order to the new ClOrdID.
    let mut order = trade.order();
    order.lmt_price = 151.0;
    let t = trade.clone();
    let modify = tokio::spawn(async move { t.modify(order).await });
    let g = ib.next().await;
    assert_eq!(g.msg_type, msg_type::ORDER_CANCEL_REPLACE_REQUEST);
    let second = get(&g, tags::CL_ORD_ID).to_string();
    assert_eq!((get(&g, 41), get(&g, 44)), (first.as_str(), "151"));
    assert_ne!(second, first);
    let mut replaced = report(&second, "5", "5", 0.0, 100.0);
    replaced.push(tags::ORIG_CL_ORD_ID, &first);
    ib.send(replaced);
    within(modify).await.unwrap().unwrap();
    assert_eq!(trade.cl_ord_id(), second);
    assert_eq!(trade.order().lmt_price, 151.0);

    // A refused modify fails the call and leaves the order as it was.
    let t = trade.clone();
    let mut order = trade.order();
    order.lmt_price = 152.0;
    let modify = tokio::spawn(async move { t.modify(order).await });
    let g = ib.next().await;
    assert_eq!(get(&g, 41), second);
    let third = get(&g, tags::CL_ORD_ID).to_string();
    ib.send(cancel_reject(&third, &second, 2, "Invalid modification"));
    match within(modify).await.unwrap().unwrap_err() {
        Error::CancelRejected {
            request, message, ..
        } => assert_eq!(
            (request, message.as_str()),
            ("modify", "Invalid modification")
        ),
        e => panic!("expected CancelRejected, got {e}"),
    }
    assert_eq!(trade.cl_ord_id(), second);
    assert_eq!(trade.order().lmt_price, 151.0);

    // Pause: IB acks the modify with 150=0.
    let t = trade.clone();
    let pause = tokio::spawn(async move { t.pause().await });
    let g = ib.next().await;
    assert_eq!(get(&g, tags::DEACTIVATE), "1");
    let paused = get(&g, tags::CL_ORD_ID).to_string();
    ib.send(report(&paused, "0", "0", 0.0, 100.0));
    within(pause).await.unwrap().unwrap();
    assert!(trade.order().deactivate);

    // A refused cancel fails the call; the order keeps working.
    let t = trade.clone();
    let cancel = tokio::spawn(async move { t.cancel().await });
    let f = ib.next().await;
    assert_eq!(f.msg_type, msg_type::ORDER_CANCEL_REQUEST);
    assert_eq!(
        (get(&f, 41), get(&f, 1), get(&f, 54), get(&f, 38)),
        (paused.as_str(), "U1", "1", "100")
    );
    ib.send(cancel_reject(
        get(&f, 11),
        &paused,
        1,
        "Order in pending state",
    ));
    assert!(matches!(
        within(cancel).await.unwrap().unwrap_err(),
        Error::CancelRejected {
            request: "cancel",
            ..
        }
    ));
    assert_eq!(trade.status(), TradeStatus::Submitted);

    let t = trade.clone();
    let cancel = tokio::spawn(async move { t.cancel().await });
    let f = ib.next().await;
    let mut cancelled = report(get(&f, 11), "4", "4", 0.0, 0.0);
    cancelled.push(tags::ORIG_CL_ORD_ID, &paused);
    ib.send(cancelled);
    within(cancel).await.unwrap().unwrap();
    assert_eq!(within(trade.done()).await.unwrap(), TradeStatus::Cancelled);
    assert_eq!(
        trade.cl_ord_ids().len(),
        6,
        "order, three modifies, two cancels"
    );
}

#[tokio::test]
async fn status_lists_every_open_order_and_refresh_asks_for_one() {
    let mut ib = FakeIb::start(None).await;
    let fix = connect(&ib).await;
    let trade = fix
        .orders()
        .place(&aapl(), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    let id = get(&ib.next().await, tags::CL_ORD_ID).to_string();
    ib.send(report(&id, "0", "0", 0.0, 100.0));

    let f = fix.clone();
    let status = tokio::spawn(async move { f.orders().status().await });
    let h = ib.next().await;
    assert_eq!(h.msg_type, msg_type::ORDER_STATUS_REQUEST);
    assert_eq!((get(&h, 1), get(&h, 11)), ("U1", "*"));
    let mut mine = report(&id, "0", "0", 0.0, 100.0);
    mine.set(tags::EXEC_TRANS_TYPE, 3);
    // An order placed in TWS, which this client has not seen.
    let mut other = report("TWS7", "0", "0", 0.0, 5.0);
    other
        .set(tags::EXEC_TRANS_TYPE, 3)
        .set(tags::SYMBOL, "MSFT")
        .set(tags::SIDE, 2)
        .set(tags::ORDER_QTY, 5)
        .push(tags::ORD_TYPE, 2)
        .push(tags::PRICE, 300)
        .push(tags::CURRENCY, "USD")
        .push(tags::EX_DESTINATION, "SMART");
    let mut end = report("*", "0", "0", 0.0, 0.0);
    end.set(tags::EXEC_TRANS_TYPE, 3);
    // A status report without a ClOrdID names no order: it is only on
    // Client::reports, and it does not merge with another order.
    let mut nameless = report("", "0", "0", 0.0, 1.0);
    nameless.remove(tags::CL_ORD_ID);
    nameless.set(tags::EXEC_TRANS_TYPE, 3);
    ib.send(mine);
    ib.send(other);
    ib.send(nameless.clone());
    ib.send(nameless);
    ib.send(end);
    let open = within(status).await.unwrap().unwrap();
    assert_eq!(open.len(), 2);
    assert_eq!(open[0].cl_ord_id(), id);
    let tws = &open[1];
    let (c, o) = (tws.contract(), tws.order());
    assert_eq!(
        (
            c.symbol.as_str(),
            c.currency.as_str(),
            o.action.as_str(),
            o.order_type.as_str(),
            o.lmt_price,
            tws.status()
        ),
        ("MSFT", "USD", "SELL", "LMT", 300.0, TradeStatus::Submitted)
    );

    // The order from TWS can be cancelled like any other.
    let t = tws.clone();
    let cancel = tokio::spawn(async move { t.cancel().await });
    let f = ib.next().await;
    assert_eq!(
        (
            get(&f, 41),
            get(&f, 55),
            get(&f, 54),
            get(&f, 38),
            get(&f, 1)
        ),
        ("TWS7", "MSFT", "2", "5", "U1"),
        "a report without an account cancels in the client's account"
    );
    let mut cancelled = report(get(&f, 11), "4", "4", 0.0, 0.0);
    cancelled.push(tags::ORIG_CL_ORD_ID, "TWS7");
    ib.send(cancelled);
    within(cancel).await.unwrap().unwrap();

    let t = trade.clone();
    let refresh = tokio::spawn(async move { t.refresh().await });
    let h = ib.next().await;
    assert_eq!(get(&h, 11), id);
    let mut status = fill(&id, "0", 0.0, 0.0, 20.0, 150.0);
    status.set(tags::EXEC_TRANS_TYPE, 3);
    ib.send(status);
    assert_eq!(
        within(refresh).await.unwrap().unwrap(),
        TradeStatus::Submitted
    );
    assert_eq!(trade.filled(), 20.0);
    assert!(trade.fills().is_empty(), "a status report is not a fill");

    // A modify made in TWS gives the order a new ClOrdID; the next request
    // refers to it.
    let mut reports = fix.reports();
    let mut in_tws = report("TWSMOD", "D", "5", 20.0, 80.0);
    in_tws.push(tags::ORIG_CL_ORD_ID, &id);
    ib.send(in_tws);
    assert_eq!(within(reports.next()).await.unwrap().cl_ord_id, "TWSMOD");
    let t = trade.clone();
    let refresh = tokio::spawn(async move { t.refresh().await });
    assert_eq!(get(&ib.next().await, 11), "TWSMOD");
    let mut status = report("TWSMOD", "0", "0", 20.0, 80.0);
    status.set(tags::EXEC_TRANS_TYPE, 3);
    ib.send(status);
    within(refresh).await.unwrap().unwrap();
    assert_eq!(trade.cl_ord_ids().last().unwrap(), "TWSMOD");
}

fn option(symbol: &str, strike: f64, right: &str) -> Contract {
    Contract {
        symbol: symbol.into(),
        sec_type: "OPT".into(),
        last_trade_date_or_contract_month: "20261218".into(),
        strike,
        right: right.into(),
        multiplier: "100".into(),
        exchange: "SMART".into(),
        currency: "USD".into(),
        ..Contract::default()
    }
}

fn combo() -> Contract {
    Contract {
        symbol: "AAPL".into(),
        sec_type: "BAG".into(),
        exchange: "SMART".into(),
        currency: "USD".into(),
        ..Contract::default()
    }
}

#[tokio::test]
async fn a_combo_is_placed_modified_and_cancelled() {
    let mut ib = FakeIb::start(None).await;
    let fix = connect(&ib).await;
    let legs = [
        Leg::new(option("AAPL", 200.0, "C"), Side::Buy, 1.0),
        Leg::new(option("AAPL", 210.0, "C"), Side::Sell, 1.0),
    ];
    let trade = fix
        .orders()
        .place_combo(
            &combo(),
            &legs,
            Order::limit(Side::Buy, 1.0, 0.8),
            Extras::default(),
        )
        .unwrap();
    let ab = ib.next().await;
    assert_eq!(ab.msg_type, msg_type::NEW_ORDER_MULTILEG);
    let sides: Vec<&str> = ab
        .fields
        .iter()
        .filter(|(t, _)| *t == tags::LEG_SIDE)
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!((get(&ab, 555), sides), ("2", vec!["1", "2"]));
    let id = get(&ab, 11).to_string();
    let mut ack = report(&id, "0", "0", 0.0, 1.0);
    ack.push(tags::MULTI_LEG_REPORTING_TYPE, 3);
    ib.send(ack);

    let t = trade.clone();
    let mut order = trade.order();
    order.total_quantity = 2.0;
    let modify = tokio::spawn(async move { t.modify(order).await });
    let ac = ib.next().await;
    assert_eq!(ac.msg_type, msg_type::MULTILEG_CANCEL_REPLACE);
    assert_eq!((get(&ac, 41), get(&ac, 38)), (id.as_str(), "2"));
    ib.send(report(get(&ac, 11), "5", "5", 0.0, 2.0));
    within(modify).await.unwrap().unwrap();

    // A leg fill (442=2) is a fill of the trade, but not of the combo's quantity.
    let mut leg = fill(get(&ac, 11), "L1", 1.0, 5.0, 1.0, 5.0);
    leg.push(tags::MULTI_LEG_REPORTING_TYPE, 2)
        .push(tags::LEG_REF_ID, 1);
    ib.send(leg);

    let t = trade.clone();
    let cancel = tokio::spawn(async move { t.cancel().await });
    let f = ib.next().await;
    assert_eq!(
        (f.msg_type.as_str(), get(&f, 167)),
        (msg_type::ORDER_CANCEL_REQUEST, "MULTILEG")
    );
    ib.send(report(get(&f, 11), "4", "4", 0.0, 0.0));
    within(cancel).await.unwrap().unwrap();
    let fills = trade.fills();
    assert_eq!(
        (fills.len(), fills[0].leg.as_str(), trade.filled()),
        (1, "1", 0.0)
    );
}

#[tokio::test]
async fn preview_returns_margin_and_commission_without_a_trade() {
    let mut ib = FakeIb::start(None).await;
    let fix = connect(&ib).await;
    let f = fix.clone();
    let preview = tokio::spawn(async move {
        f.orders()
            .preview(&aapl(), Order::limit(Side::Buy, 100.0, 150.0))
            .await
    });
    let d = ib.next().await;
    assert_eq!(get(&d, tags::WHAT_IF), "1");
    let mut answer = report(get(&d, 11), "A", "A", 0.0, 100.0);
    answer
        .set(tags::EXEC_TRANS_TYPE, 3)
        .push(tags::WHAT_IF, 1)
        .push(tags::INIT_MARGIN, 21603.94)
        .push(tags::MAINT_MARGIN, 11571.19)
        .push(tags::EQUITY_WITH_LOAN, 6000329.05)
        .push(tags::MARGIN_CURRENCY, "USD")
        .push(tags::MIN_COMMISSIONS, 0.1)
        .push(tags::MAX_COMMISSIONS, 0.3)
        .push(tags::COMMISSION_CURRENCY, "USD");
    ib.send(answer);
    let w = within(preview).await.unwrap().unwrap();
    assert_eq!(
        (
            w.init_margin,
            w.maint_margin,
            w.min_commission,
            w.max_commission
        ),
        (Some(21603.94), Some(11571.19), Some(0.1), Some(0.3))
    );
    assert_eq!(w.commission_currency, "USD");
    assert!(fix.orders().open().is_empty());

    // A rejected preview fails with IB's text.
    let f = fix.clone();
    let preview = tokio::spawn(async move {
        f.orders()
            .preview(&aapl(), Order::limit(Side::Buy, 1e9, 150.0))
            .await
    });
    let d = ib.next().await;
    let mut rejected = report(get(&d, 11), "8", "8", 0.0, 0.0);
    rejected.push(tags::TEXT, "Over credit limit");
    ib.send(rejected);
    assert!(matches!(
        within(preview).await.unwrap().unwrap_err(),
        Error::OrderRejected { message, .. } if message == "Over credit limit"
    ));
}

fn ack(alloc_id: &str, status: u32) -> Message {
    let mut m = Message::new(msg_type::ALLOCATION_ACK);
    m.push(tags::ALLOC_ID, alloc_id)
        .push(tags::TRADE_DATE, "20261123")
        .push(tags::ALLOC_STATUS, status);
    m
}

#[tokio::test]
async fn an_allocation_waits_for_its_ack_and_later_acks_stream() {
    let mut ib = FakeIb::start(None).await;
    let fix = connect(&ib).await;
    let mut acks = fix.allocations().acks();
    let allocation = Allocation {
        contract: aapl(),
        action: Side::Buy.into(),
        quantity: 2.0,
        avg_price: 2.535,
        trade_date: "20261123".into(),
        brokers: vec![("U234567".into(), 1.0), ("U345678".into(), 1.0)],
    };
    let f = fix.clone();
    let a = allocation.clone();
    let send = tokio::spawn(async move { f.allocations().send(&a).await });
    let j = ib.next().await;
    assert_eq!(j.msg_type, msg_type::ALLOCATION_INSTRUCTION);
    assert_eq!(
        (get(&j, 71), get(&j, 53), get(&j, 78), get(&j, 1)),
        ("0", "2", "2", "U1")
    );
    let id = get(&j, tags::ALLOC_ID).to_string();
    ib.send(ack(&id, 3));
    let first = within(send).await.unwrap().unwrap();
    assert_eq!(
        (first.alloc_id.as_str(), first.status()),
        (id.as_str(), AllocStatus::Received)
    );
    ib.send(ack(&id, 0));
    assert_eq!(
        within(acks.next()).await.unwrap().status(),
        AllocStatus::Received
    );
    assert_eq!(
        within(acks.next()).await.unwrap().status(),
        AllocStatus::Accepted
    );

    let f = fix.clone();
    let send = tokio::spawn(async move { f.allocations().send(&allocation).await });
    let j = ib.next().await;
    let mut rejected = ack(get(&j, tags::ALLOC_ID), 1);
    rejected
        .push(tags::ALLOC_REJ_CODE, 7)
        .push(tags::TEXT, "after the deadline");
    ib.send(rejected);
    assert!(matches!(
        within(send).await.unwrap().unwrap_err(),
        Error::AllocationRejected { code: 7, .. }
    ));
}

#[tokio::test]
async fn bulletins_stream_typed() {
    let ib = FakeIb::start(None).await;
    let fix = connect(&ib).await;
    let mut bulletins = fix.bulletins();
    for (urgency, text) in [(1, "Exchange halted"), (2, "Maintenance tonight")] {
        let mut b = Message::new(msg_type::NEWS);
        b.push(tags::URGENCY, urgency)
            .push(tags::HEADLINE, text)
            .push(tags::DAILY_NEW_ID, 42)
            .push(tags::SECURITY_EXCHANGE, "ALL");
        ib.send(b);
    }
    let first = within(bulletins.next()).await.unwrap();
    assert_eq!(
        (
            first.urgency,
            first.headline.as_str(),
            first.exchange.as_str()
        ),
        (Urgency::Flash, "Exchange halted", "ALL")
    );
    assert_eq!(
        within(bulletins.next()).await.unwrap().urgency,
        Urgency::Background
    );
    fix.close();
    assert_eq!(within(bulletins.next()).await, None, "the stream ends");
}

#[tokio::test]
async fn exercise_sends_the_exercise_tags() {
    let mut ib = FakeIb::start(None).await;
    let fix = connect(&ib).await;
    let trade = fix
        .orders()
        .exercise(
            &option("AAPL", 200.0, "C"),
            Order::market(Side::Sell, 1.0),
            ExerciseType::Exercise,
            true,
        )
        .unwrap();
    let d = ib.next().await;
    assert_eq!((get(&d, 6809), get(&d, 8012)), ("1", "1"));
    let mut done = report(get(&d, 11), "2", "2", 1.0, 0.0);
    done.set(tags::EXEC_ID, "X1")
        .set(tags::LAST_SHARES, 1)
        .push(tags::LAST_MKT, "OCC")
        .push(tags::OPTION_EXERCISE_TYPE, 1);
    ib.send(done);
    assert_eq!(within(trade.done()).await.unwrap(), TradeStatus::Filled);
    let fill = &trade.fills()[0];
    assert_eq!(fill.market, "OCC", "the clearing house");
    // Without TransactTime (60) a fill has the time it arrived.
    let age = chrono::Utc::now() - fill.time;
    assert!(age.num_seconds().abs() < 5, "{:?}", fill.time);
}

#[tokio::test]
async fn a_reconnect_resends_what_was_missed_and_trades_survive() {
    let path = std::env::temp_dir().join(format!("ibkit-fix-client-{}.seq", std::process::id()));
    for p in [path.clone(), path.with_extension("seq.msgs")] {
        let _ = std::fs::remove_file(p);
    }
    let mut ib = FakeIb::start(Some(path.clone())).await;
    let fix = Client::connect(&ib.addr)
        .sender_comp_id("CLIENT")
        .account("U1")
        .request_timeout(Some(WAIT))
        .reconnect(Duration::from_millis(50))
        .await
        .unwrap();
    let trade = fix
        .orders()
        .place(&aapl(), Order::limit(Side::Buy, 100.0, 150.0))
        .unwrap();
    let id = get(&ib.next().await, tags::CL_ORD_ID).to_string();
    ib.send(report(&id, "0", "0", 0.0, 100.0));
    let mut updates = trade.updates();
    assert_eq!(
        within(updates.next()).await,
        Some(TradeUpdate::Status {
            status: TradeStatus::Submitted
        })
    );

    ib.drop_connection().await;
    // While the client is away, IB fills the order: the report gets the
    // next sequence number in IB's store.
    let mut offline = Session::new(
        SessionConfig::acceptor("IB", "CLIENT"),
        Box::new(FileStore(path.clone())),
    );
    offline.send(fill(&id, "E1", 100.0, 150.0, 100.0, 150.0), Instant::now());
    drop(offline);

    // The client logs on again, sees the gap, asks for a resend, and the
    // trade it already had gets the fill.
    assert_eq!(within(trade.done()).await.unwrap(), TradeStatus::Filled);
    assert_eq!(trade.fills()[0].exec_id, "E1");
    assert!(fix.is_connected());
    for p in [path.clone(), path.with_extension("seq.msgs")] {
        let _ = std::fs::remove_file(p);
    }
}

#[tokio::test]
async fn connect_says_what_is_missing() {
    let ib = FakeIb::start(None).await;
    let no_account = Client::connect(&ib.addr)
        .sender_comp_id("CLIENT")
        .await
        .unwrap_err();
    assert!(
        no_account.to_string().contains("set the account"),
        "{no_account}"
    );
    let no_port = Client::connect("localhost")
        .sender_comp_id("CLIENT")
        .account("U1")
        .await
        .unwrap_err();
    assert!(no_port.to_string().contains("host:port"), "{no_port}");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed = listener.local_addr().unwrap().to_string();
    drop(listener);
    let refused = Client::connect(&closed)
        .sender_comp_id("CLIENT")
        .account("U1")
        .await
        .unwrap_err();
    assert!(matches!(refused, Error::Connect { .. }), "{refused}");
}

#[tokio::test]
async fn close_ends_is_connected_at_once() {
    let ib = FakeIb::start(None).await;
    let fix = connect(&ib).await;
    assert!(fix.is_connected());
    fix.close();
    assert!(!fix.is_connected());
}

#[tokio::test]
async fn connect_sends_the_logon_fields() {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let logon = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = vec![0; 4096];
        let n = sock.read(&mut buf).await.unwrap();
        String::from_utf8_lossy(&buf[..n]).into_owned()
    });
    // Nothing answers the Logon, so the connect times out.
    let err = Client::connect(&addr)
        .sender_comp_id("CLIENT")
        .account("U1")
        .logon_fields(vec![(553, "user".into()), (554, "secret".into())])
        .max_latency(None)
        .timeout(Duration::from_millis(300))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Logon(_)), "{err}");
    let logon = within(logon).await.unwrap();
    assert!(
        logon.contains("\x01553=user\x01554=secret\x01"),
        "{logon:?}"
    );
}

/// `value` as JSON, and back.
fn round_trip<T>(value: &T) -> serde_json::Value
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_value(value).unwrap();
    let back: T = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(&back, value, "{json}");
    json
}

#[test]
fn the_api_types_cross_as_camel_case_json() {
    use serde_json::json;
    assert_eq!(round_trip(&Trail::Amount(0.5)), json!({"amount": 0.5}));
    assert_eq!(
        round_trip(&Decider::Person("P1".into())),
        json!({"person": "P1"})
    );
    assert_eq!(round_trip(&CompeteOffset::UpToMid), json!("upToMid"));
    assert_eq!(round_trip(&CompeteOffset::Offset(0.02)), json!(0.02));
    let order = Order::peg_to_best(
        Side::Buy,
        100.0,
        150.0,
        PegBest {
            compete_against_best_offset: Some(CompeteOffset::UpToMid),
            ..PegBest::default()
        },
    );
    assert_eq!(round_trip(&order)["competeAgainstBestOffset"], "upToMid");
    assert_eq!(
        round_trip(&Algo::ArrivalPx {
            max_pct_vol: 0.1,
            risk_aversion: RiskAversion::GetDone,
            window: AlgoWindow::default(),
            force_completion: true,
        }),
        json!({
            "type": "arrivalPx",
            "maxPctVol": 0.1,
            "riskAversion": "getDone",
            "window": {"start": null, "end": null, "allowPastEnd": false},
            "forceCompletion": true,
        })
    );
    let twap: Algo = serde_json::from_value(json!({"type": "twap"})).unwrap();
    assert_eq!(
        twap,
        Algo::Twap {
            window: AlgoWindow::default()
        }
    );
    round_trip(&AdjustableStop {
        trigger: 99.0,
        adjusted: Adjusted::TrailLimit {
            stop: 98.0,
            limit: 97.5,
            trail: Trail::Percent(1.0),
        },
    });
    assert_eq!(
        round_trip(&ShortSale::OtherBroker {
            mpid: "ABCD".into()
        }),
        json!({"type": "otherBroker", "mpid": "ABCD"})
    );
    round_trip(&ShortSale::Exempt {
        reason: ExemptReason::OddLot,
    });
    round_trip(&Mifir {
        decision: Some(Decider::Algo("A1".into())),
        execution: Some(Decider::Person("P1".into())),
    });
    round_trip(&Volatility {
        percent: 30.0,
        period: VolatilityPeriod::Annual,
        continuous_update: true,
        reference: VolatilityReference::BidOrAsk,
        hedge: Hedge::Market,
        underlying_range: Some((90.0, 110.0)),
    });
    round_trip(&PegToBenchmark {
        starting_price: 1.0,
        reference_price: 2.0,
        range: None,
        change: Some(PegChange {
            amount: 0.1,
            per_reference_change: 0.2,
            decrease: true,
        }),
    });
    let extras = Extras {
        allocations: vec![("U2".into(), 60.0)],
        smart_strategy: Some(SmartStrategy::HighestRebate),
        capacity: Some(Capacity::MarketMaker),
        hkidr: Some(Hkidr {
            short_code: 7,
            ce_number: None,
        }),
        facilitation: Some(Facilitation {
            cl_ord_id: "F1".into(),
            clearing_firm: String::new(),
            clearing_account: String::new(),
            open_close: "O".into(),
            capacity: Capacity::Firm,
            percentage: Some(40.0),
            solicitation: false,
        }),
        ..Extras::default()
    };
    assert_eq!(round_trip(&extras)["allocations"], json!([["U2", 60.0]]));
    let extras: Extras = serde_json::from_value(json!({"staged": true})).unwrap();
    assert!(extras.staged);
    let leg: Leg = serde_json::from_value(json!({
        "contract": {"symbol": "AAPL", "secType": "STK"},
        "side": "sell",
        "ratio": 1.0,
        "shortSale": {"type": "ibLocates"},
        "cross": ["O", "buy"],
    }))
    .unwrap();
    assert_eq!(leg.short_sale, Some(ShortSale::IbLocates));
    round_trip(&leg);
    let fill = Fill {
        exec_id: "E1".into(),
        time: chrono::DateTime::from_timestamp_millis(1_767_623_401_250).unwrap(),
        report: ExecutionReport {
            what_if: WhatIf {
                init_margin: Some(1.0),
                ..WhatIf::default()
            },
            ..ExecutionReport::default()
        },
        ..Fill::default()
    };
    let json = round_trip(&TradeUpdate::Corrected {
        exec_id: "E0".into(),
        fill: Box::new(fill),
    });
    assert_eq!(json["type"], "corrected");
    assert_eq!(json["execId"], "E0");
    assert_eq!(json["fill"]["time"], "2026-01-05T14:30:01.250Z");
    assert_eq!(json["fill"]["report"]["whatIf"]["initMargin"], 1.0);
    round_trip(&TradeUpdate::Status {
        status: TradeStatus::PendingCancel,
    });
    round_trip(&Bulletin {
        urgency: Urgency::Flash,
        ..Bulletin::default()
    });
    round_trip(&AllocationAck::default());
    round_trip(&Allocation {
        brokers: vec![("BRK".into(), 100.0)],
        ..Allocation::default()
    });
    assert_eq!(round_trip(&ExerciseType::Lapse), json!("lapse"));
}

/// (tag, value) pairs of `m` as "tag=value" strings.
fn pairs(m: &Message) -> Vec<String> {
    m.fields.iter().map(|(t, v)| format!("{t}={v}")).collect()
}

fn has(m: &Message, expected: &[&str]) {
    let p = pairs(m);
    for e in expected {
        assert!(p.iter().any(|f| f == e), "{e} missing from {p:?}");
    }
}

#[test]
fn typed_order_features_lower_to_ibs_tags() {
    let x = Extras::default();
    let build = |o: &Order| {
        x.new_order(
            "C1",
            &aapl(),
            &Order {
                account: "U1".into(),
                ..o.clone()
            },
        )
        .unwrap()
    };

    has(
        &build(&Order::midpoint_peg(Side::Buy, 100.0, 150.0)),
        &["40=P", "18=M", "211=0", "44=150"],
    );
    has(
        &build(&Order::relative(Side::Sell, 100.0, 0.05, 80.0)),
        &["40=P", "18=R", "211=0.05", "44=80"],
    );
    has(
        &build(&Order::passive_relative(Side::Sell, 100.0, 0.5, 80.0)),
        &["40=PSVR", "211=0.5"],
    );
    has(
        &build(&Order::trailing_stop(
            Side::Sell,
            100.0,
            Trail::Percent(5.0),
        )),
        &["40=P", "18=a", "211=5", "6268=100"],
    );
    has(
        &build(&Order::trailing_stop_limit(
            Side::Sell,
            100.0,
            15.1,
            Trail::Amount(0.5),
            -0.1,
        )),
        &["40=TSL", "44=15.1", "211=0.5", "6370=-0.1"],
    );
    has(
        &build(&Order::snap_to_midpoint(Side::Buy, 100.0, 0.02)),
        &["40=SMID", "211=0.02"],
    );
    has(
        &build(&Order::market_if_touched(Side::Buy, 100.0, 149.0)),
        &["40=J", "99=149"],
    );
    has(
        &build(&Order::limit_on_close(Side::Buy, 100.0, 150.0)),
        &["40=B", "44=150"],
    );
    has(
        &build(&Order::peg_to_best(
            Side::Buy,
            100.0,
            150.0,
            PegBest {
                min_compete_size: Some(200),
                compete_against_best_offset: Some(CompeteOffset::UpToMid),
                even_mid_offset: Some(0.01),
                odd_mid_offset: Some(0.005),
            },
        )),
        &[
            "40=E2M",
            "8411=200",
            "8412=UpToMid",
            "8403=0.01",
            "8404=0.005",
        ],
    );
    has(
        &build(&Order::peg_to_benchmark(
            Side::Buy,
            100.0,
            PegToBenchmark {
                starting_price: 150.0,
                reference_price: 400.0,
                range: Some((390.0, 410.0)),
                change: Some(PegChange {
                    amount: 1.0,
                    per_reference_change: 2.0,
                    decrease: true,
                }),
            },
        )),
        &[
            "40=PB", "18=R", "99=150", "6580=400", "6152=390", "6153=410", "6938=-1", "6939=2",
        ],
    );
    has(
        &build(&Order::volatility(
            Side::Sell,
            10.0,
            Volatility {
                percent: 35.0,
                period: VolatilityPeriod::Annual,
                continuous_update: true,
                reference: VolatilityReference::BidOrAsk,
                hedge: Hedge::Market,
                underlying_range: None,
            },
        )),
        &["9816=35", "6280=2", "6275=2", "6279=2", "6290=1"],
    );

    let limit = Order::limit(Side::Buy, 100.0, 150.0);
    has(
        &build(&limit.clone().algo(Algo::PctVol {
            pct_vol: 0.1,
            window: AlgoWindow {
                start: Some("20261123-14:30:00".into()),
                end: None,
                allow_past_end: true,
            },
            no_take_liq: true,
            include_block_trades: false,
        })),
        &[
            "18=e",
            "847=PctVol",
            "8706=0.1",
            "8708=20261123-14:30:00",
            "8700=1",
            "8704=1",
            "6205=1",
        ],
    );
    has(
        &build(&limit.clone().algo(Algo::Adaptive {
            priority: AdaptivePriority::Patient,
        })),
        &["847=Adaptive", "8719=Patient"],
    );
    has(
        &build(&limit.clone().algo(Algo::ArrivalPx {
            max_pct_vol: 0.2,
            risk_aversion: RiskAversion::GetDone,
            window: AlgoWindow::default(),
            force_completion: true,
        })),
        &["847=ArrivalPx", "849=0.2", "8707=GetDon", "8703=1"],
    );
    has(
        &build(&limit.clone().oca("g1", OcaType::ReduceWithBlock)),
        &["583=IBOCAGROUP g1", "6209=ReduceOnFillWBlock"],
    );
    has(
        &build(&limit.clone().short_sale(ShortSale::OtherBroker {
            mpid: "ABCD".into(),
        })),
        &["54=5", "6086=2", "114=N", "5700=ABCD"],
    );
    has(
        &build(&limit.clone().short_sale(ShortSale::Exempt {
            reason: ExemptReason::DomesticArbitrage,
        })),
        &["54=6", "1688=5"],
    );
    has(
        &build(&limit.clone().mifir(Mifir {
            decision: Some(Decider::Algo("A1".into())),
            execution: Some(Decider::Person("P1".into())),
        })),
        &["8243=A1", "8254=P1"],
    );
    has(
        &build(
            &limit
                .clone()
                .auction(AuctionStrategy::Improve)
                .trigger(TriggerMethod::LastOrBidAsk),
        ),
        &["6173=2", "6115=7"],
    );
    has(
        &build(&limit.clone().ats_reroute(30)),
        &["8405=30", "6287=1"],
    );
    has(
        &build(
            &Order::stop(Side::Sell, 100.0, 140.0).adjustable_stop(AdjustableStop {
                trigger: 145.0,
                adjusted: Adjusted::StopLimit {
                    stop: 143.0,
                    limit: 142.5,
                },
            }),
        ),
        &["6257=1", "6258=145", "6259=143", "6261=4", "6262=142.5"],
    );

    let es = Contract {
        symbol: "ES".into(),
        sec_type: "FUT".into(),
        last_trade_date_or_contract_month: "202612".into(),
        exchange: "CME".into(),
        currency: "USD".into(),
        ..Contract::default()
    };
    let fut = Order {
        account: "U1".into(),
        ..limit.clone().cme(false, "OP1")
    };
    assert!(
        x.new_order("F1", &es, &fut)
            .unwrap_err()
            .0
            .contains("sender location id")
    );
    let located = Extras {
        sender_location_id: Some("US,NY".into()),
        ..Extras::default()
    };
    has(
        &located.new_order("F1", &es, &fut).unwrap(),
        &["1028=N", "8089=OP1", "142=US,NY"],
    );

    let fop = Contract {
        sec_type: "FOP".into(),
        right: "C".into(),
        strike: 6000.0,
        ..es.clone()
    };
    let exercise = located
        .new_exercise("X1", &fop, &fut, ExerciseType::Exercise, false)
        .unwrap();
    has(&exercise, &["6809=1", "8012=0", "142=US,NY", "167=FOP"]);

    let more = Extras {
        parent: Some("P1".into()),
        capacity: Some(Capacity::Firm),
        smart_strategy: Some(SmartStrategy::HighestRebate),
        hkidr: Some(Hkidr {
            short_code: 1234,
            ce_number: Some("AB1".into()),
        }),
        close_odd_lot: true,
        dividend_schedule: vec![("20270101".into(), 0.5), ("20270401".into(), 0.6)],
        allocations: vec![("U2".into(), 60.0), ("U3".into(), 40.0)],
        ..Extras::default()
    };
    has(
        &more
            .new_order(
                "C2",
                &aapl(),
                &Order {
                    account: "F1".into(),
                    ..limit
                },
            )
            .unwrap(),
        &[
            "6107=P1",
            "6122=f",
            "6559=1",
            "8429=1234",
            "8431=AB1",
            "8229=CLOSEODD",
            "6458=20270101/0.5,20270401/0.6",
            "78=2",
            "79=U2",
            "80=60",
        ],
    );
}

#[test]
fn combo_legs_carry_ibs_short_sale_and_clearing_tags() {
    let stock = Contract {
        primary_exchange: "NASDAQ".into(),
        ..Contract::stock("AAPL", "SMART", "USD")
    };
    let legs = [
        Leg::new(option("AAPL", 200.0, "C"), Side::Buy, 1.0),
        Leg {
            short_sale: Some(ShortSale::OtherBroker {
                mpid: "ABCD".into(),
            }),
            clearing_firm: "CF1".into(),
            ..Leg::new(stock, Side::Sell, 100.0)
        },
    ];
    let order = Order {
        account: "U1".into(),
        ..Order::limit(Side::Buy, 1.0, 1.5).non_guaranteed()
    };
    let m = Extras::default()
        .new_combo("C1", &combo(), &legs, &order)
        .unwrap();
    let p = pairs(&m);
    let leg_tags: Vec<&String> = p
        .iter()
        .filter(|f| {
            ["624=", "654=", "6215=", "6216=", "6680="]
                .iter()
                .any(|t| f.starts_with(t))
        })
        .collect();
    assert_eq!(
        leg_tags,
        [
            "624=1",
            "654=1",
            "6215=",
            "6216=",
            "6680=",
            "624=5",
            "654=2",
            "6215=N",
            "6216=ABCD",
            "6680=CF1"
        ]
    );
    has(&m, &["6086=2", "6248=1"]);
}
