# ibkit

ibkit is an Interactive Brokers client with a Rust core and Python bindings. It replaces
[ib_async](https://github.com/ib-api-reloaded/ib_async) and
[ib_insync](https://github.com/erdewit/ib_insync) and covers the three IBKR APIs:

| API                                  | Crate       | What it does                                                                                                                           |
| ------------------------------------ | ----------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| TWS API (socket to TWS / IB Gateway) | `ibkit-tws` | Wire protocol, every request and every server message, async client                                                                    |
| TWS API, high level                  | `ibkit`     | `Client` with contracts, market data and orders; the ib_async-style `IB` in `ibkit::compat::ib_async`                                  |
| Web API (Client Portal)              | `ibkit-web` | `Client` with every operation of IBKR's OpenAPI documents, WebSocket streaming, OAuth 1.0a and 2.0                                     |
| FIX                                  | `ibkit-fix` | FIX 4.2 codec, session layer, async initiator, `Client` with IB's order types                                                          |
| Python                               | `ibkit-py`  | PyO3 extension plus the `ibkit` Python package (`ibkit.connect`, `ibkit.fix.connect`, and the ib_async API in `ibkit.compat.ib_async`) |

## Python quick start

```python
import ibkit
from ibkit import Contract, Order

with ibkit.connect('127.0.0.1', 7497, client_id=1) as ib:
    aapl = ib.contracts.stock('AAPL')  # a new Contract with con_id set
    quote = ib.market.quote(aapl)
    print(quote.bid, quote.ask, quote.mid)  # None when IB sent no value

    with ib.market.stream(aapl) as quotes:  # leaving the block or loop cancels
        for q in quotes:
            print(q.last)
            if q.last is not None:
                break

    trade = ib.orders.place(aapl, Order.limit('buy', 100, 150.0))
    for update in trade.updates():  # StatusUpdate or FillUpdate, from placement
        print(update)
    print(trade.wait(timeout=30))  # TradeStatus.FILLED
```

The asyncio client has the same names and parameters. The calls that wait
for TWS are coroutines; the calls that only send (place, stream, cancel,
modify) return at once in both clients:

```python
async with ibkit.connect_async() as ib:
    aapl = await ib.contracts.resolve(Contract.stock('AAPL'))
    async with ib.market.stream(aapl) as quotes:
        async for q in quotes:
            print(q.mid)
    trade = ib.orders.place(aapl, Order.market('sell', 100))
    status = await trade.wait()
```

### What the client has

The client groups its calls by what you do. Every stream is a `with` /
`for` (or `async with` / `async for`) object: leaving the block or the
loop, or `close()`, cancels the subscription, and a TWS refusal ends the
iteration with `RequestError` (with `.code`). Streams with a current value
have `latest`.

Contracts:

```python
chains = ib.contracts.option_chains(aapl)  # OptionChain per exchange
fop = ib.contracts.option_chains(es_future, exchange='CME')  # options on a future
rule = ib.contracts.market_rule(
    26
)  # PriceIncrement list, from details().market_rule_ids
parts = ib.contracts.smart_components(quote.bbo_exchange)
```

Market data:

```python
from ibkit import GenericTick, TickKind, WhatToShow

with ib.market.stream(aapl, generic_ticks=[GenericTick.SHORTABLE]) as quotes:
    ...  # Quote: a typed field for every tick type (halted, rt_volume, bid_efp, ...)
nbbo = ib.market.quote_with(aapl, regulatory=True)  # IB charges 0.01 USD
with ib.market.stream(
    future, generic_ticks=[GenericTick.FUTURES_OPEN_INTEREST], generic_only=True
) as quotes:
    ...
with ib.market.depth(aapl, rows=10, smart=True) as books:  # OrderBook after each change
    for book in books:
        print(book.bids[0].price)
with ib.market.ticks(aapl, TickKind.LAST, history_ticks=100) as ticks:
    ...  # LastTick, BidAskTick, MidPointTick; the last 100 trades first
with ib.market.bars(aapl, what_to_show=WhatToShow.MIDPOINT) as bars:
    ...  # five-second Bars
greeks = ib.market.implied_volatility(option, option_price=2.5, underlying_price=150)
ib.market.set_data(ibkit.MarketData.DELAYED)
```

History (times are timezone-aware UTC `datetime`s, trading dates are
`date`s; a naive `datetime` is refused):

```python
from ibkit import BarSize, Period

bars = ib.history.bars(
    aapl, Period.days(5), BarSize.HOUR_1, what_to_show=WhatToShow.TRADES
)
with ib.history.stream(aapl, Period.days(1), BarSize.MIN_1) as live:
    ...  # the bars, then updates
sessions = ib.history.schedule(aapl, Period.days(5)).sessions
ticks = ib.history.ticks(aapl, WhatToShow.BID_ASK, count=100)
first = ib.history.earliest(aapl)
histogram = ib.history.histogram(aapl, Period.weeks(1))
```

Orders. `Order` has every field of TWS's order, with `None` for "not
set"; set any of them with `dataclasses.replace`, and add IB's order
features with the `with_` methods (the order features of the Rust core,
the same as `ibkit.fix.Order` has):

```python
import dataclasses
from ibkit import (
    AdjustableStop,
    AdjustedStop,
    Algo,
    AdaptivePriority,
    ExecutionFilter,
    ExerciseAction,
    OcaType,
    PriceCondition,
)

order = dataclasses.replace(
    Order.limit('buy', 100, 150.0)
    .with_algo(Algo.adaptive(AdaptivePriority.NORMAL))
    .with_oca('exit', OcaType.CANCEL_WITH_BLOCK)
    .with_conditions([PriceCondition(con_id=265598, exch='SMART', price=160.0)])
    .with_adjustable_stop(AdjustableStop(155.0, AdjustedStop(stop=151.0))),
    tif='GTC',
    outside_rth=True,
    fa_group='Growth',
)
trade = ib.orders.place(aapl, order)
trade.modify(quantity=200, good_till_date='20260102 15:00:00 UTC')  # any Order field
trade.cancel_with(manual_time=now)  # also ext_operator= and manual=
print(trade.why_held, trade.last_fill_price, trade.advanced_reject)
with ib.orders.bound() as bound:  # orders that TWS binds to an API order id
    ...

preview = ib.orders.preview(
    aapl, Order.limit('buy', 100, 150.0)
)  # margin and commission
others = ib.orders.all_open()  # every client's open orders
done = ib.orders.completed(api_only=True)
fills = ib.orders.executions(ExecutionFilter(symbol='AAPL', last_days=3))
ib.orders.exercise(
    option, ExerciseAction.EXERCISE, 1, account='U123', override_rules=True
)
```

Account, advisor, scanner, news, WSH and display groups:

```python
from ibkit import AccountTag, ScannerSubscription, WshFilter, DisplayContract

values = ib.account.summary(tags=[AccountTag.NET_LIQUIDATION])
snapshot = ib.account.values()  # values and portfolio of the account
positions = ib.account.positions()
with ib.account.pnl() as pnl:
    print(next(iter(pnl)).daily_pnl)
with ib.account.updates() as updates:  # ValueUpdate, PortfolioUpdate, TimeUpdate
    print(updates.latest.portfolio)
with ib.account.positions_stream() as live:  # also summary_stream,
    ...  # model_values_stream and model_positions_stream
xml = ib.advisor.read(ibkit.AdvisorData.GROUPS)
rows = ib.scanner.scan(
    ScannerSubscription('STK', 'STK.US.MAJOR', 'TOP_PERC_GAIN', rows=10)
)
headlines = ib.news.headlines(265598, ['BRFG'], max=20)
article = ib.news.article(
    'BRFG', headlines[0].article_id
)  # TextArticle or BinaryArticle
with ib.news.ticks(aapl, provider='BRFG') as news:  # live NewsHeadlines
    ...
with ib.news.bulletins() as bulletins:
    ...
events = ib.wsh.events(WshFilter.contract(265598))  # IB's JSON
with ib.display_groups.subscribe(1) as group:
    group.update(DisplayContract(265598, 'SMART'))  # every linked TWS window shows AAPL
```

The connection: `ib.server_time()`, `ib.user_info()`, `ib.set_log_level(LogLevel.DETAIL)`,
`ib.config()` and `ib.update_config(ConfigUpdate(...))` (server version 219
and 221 or newer). `connect` also takes `connect_options` (for example
`'+PACEAPI'`), `optional_capabilities` and `verify=Verify(api_name,
api_version, sign)` for registered API vendors; an exception of `sign` fails
the connect.

What the API does for you:

- `contracts.resolve` returns a new, complete `Contract`; it never changes
  its input. It raises `ContractNotFoundError` when IB knows no such
  contract and `AmbiguousContractError` (with `.candidates`) when several
  match.
- A slow reader of a quote stream gets the latest quote, not a backlog;
  `close()` from another thread or task also ends a loop that waits.
- `orders.place` gives the order its id; `trade.wait()` returns the final
  `TradeStatus` or raises `OrderRejectedError` (with `.order_id`, `.code`
  and `.reason`, the TWS text). `trade.updates()` gives every status change
  and fill since the order was placed, then new ones, and ends when the
  order is done; an order that TWS refuses (also with error 321) is
  rejected at once. `trade.modify(**changes)` sends the order again under
  the same id with any fields of `Order` changed (pyright checks the
  names; an unknown name raises `InvalidArgumentError` with the list of
  fields), and `trade.cancel()` cancels it.
- TWS has one account update and one position subscription per
  connection: a second `updates()` or `positions_stream()`, or `values()`
  or `positions()` while one is open, raises `InvalidArgumentError`.
- Data classes are frozen, with snake_case fields and `None` where IB sent
  no value. The TWS types (`Order`, `Contract`, `ContractDetails`,
  `Execution`, `OrderState`, ...) have every field of the Rust types,
  generated by `scripts/gen_tws_models.py`: IB's "not set" values
  (`UNSET_DOUBLE`, `UNSET_INTEGER`, an empty text) read as `None`, and
  `None` is sent as them. The names are the snake_case of TWS's, except
  `Order.side`, `quantity`, `limit_price` and `stop_price` (TWS's
  `action`, `totalQuantity`, `lmtPrice` and `auxPrice`) and
  `Execution.account` (`acctNumber`). A `Fill` has `commission_report`
  and `realized_pnl`, which are `None` until TWS sends the report.
  Enums are string enums. Inputs with many options are keyword arguments
  (`depth(rows=, smart=)`, `bars(what_to_show=, end=, use_rth=)`) or data
  classes (`ExecutionFilter`, `ScannerSubscription`, `WshFilter`,
  `ConfigUpdate`).
- `Contract.stock`, `Contract.option`, `Contract.future` and
  `Contract.forex('EURUSD')` build the contracts; `Order.market`,
  `Order.limit`, `Order.stop` and `Order.stop_limit` build the orders.
- `client.close()` (`await client.close()` in asyncio, or leaving the
  `with` block) closes the connection after the requests sent so far have
  gone out.
- The sync client updates without an event loop, and its blocking calls
  stop on Ctrl-C. They also work in a notebook.

The package is typed (`py.typed`; pyright reports 100% type completeness).

### FIX

`ibkit.fix` is IB's FIX interface in the same shape:

```python
from ibkit import fix

with fix.connect(
    '127.0.0.1',
    4101,
    sender_comp_id='myuser',
    account='U1234567',
    store='ibkit-fix.seq',
    reconnect=5,
) as session:
    aapl = fix.Contract.stock('AAPL')
    order = fix.Order.midpoint_peg('buy', 100, 150.0).algo(
        fix.Algo.vwap(max_pct_vol=0.1)
    )
    trade = session.orders.place(aapl, order)
    for update in trade.updates():  # TradeUpdate: STATUS, FILL, BUSTED or CORRECTED
        print(update.type, update.status, update.fill)
    print(trade.wait(timeout=30))  # TradeStatus.FILLED, or fix.OrderRejectedError
```

- `fix.Order` is the TWS order that IB's FIX tags are built from. IB's order
  types are constructors (`market_on_close`, `relative`, `peg_to_best`,
  `trailing_stop`, `volatility`, ...) and its features are builder methods
  that return a new order (`algo`, `oca`, `adjustable_stop`, `conditions`,
  `cme`, `mifir`, `short_sale`, `auction`, `pair_trade`, `trigger`,
  `ats_reroute`, `non_guaranteed`). The builders run in the Rust core, so
  there is one mapping to tags.
- `orders.place_with(contract, order, fix.Extras(...))` sends the IB tags that
  have no order field (parent, allocations, smart strategy, HKEX ids, ...);
  `orders.place_combo(combo, legs, order)` sends a multileg order,
  `orders.exercise` an option exercise, `orders.preview` a what-if
  (`WhatIf`), and `orders.status()` asks IB for every open order.
- `trade.modify(lmt_price=151)` (also `total_quantity`, `aux_price`, `tif`,
  `good_till_date`, `order_ref`), `trade.pause()`, `trade.resume()` and `trade.cancel()` wait for IB's
  answer and raise `fix.CancelRejectedError` when IB refuses, so in the
  asyncio client they are coroutines. `trade.refresh()` asks IB for the
  status.
- `allocations.send`, `replace` and `cancel` wait for IB's first ack
  (`AllocationRejectedError` on a reject); `allocations.acks()`,
  `session.bulletins()`, `session.reports()` and `session.messages()` are
  feeds. `session.send(msg_type, fields)` sends any other message.
- `fix.connect_async` gives the asyncio client. `tls=fix.Tls(ca_file)`,
  `on_behalf_of=fix.OnBehalfOf(comp_id, sub_id)`, `heartbeat`,
  `reset_on_logon`, `compression`, `sender_location_id`, `logon_fields`
  (extra Logon tags) and `max_latency` (the SendingTime check) set up the
  session. A `Fill.time` is a UTC `datetime`.

Errors: `RequestError`, `ContractNotFoundError`, `AmbiguousContractError`,
`MarketDataReroutedError` (TWS has no data for a CFD and names the
underlying in `.con_id` and `.exchange`),
`OrderRejectedError` (with `.code` and `.reason`; TWS raises its subclass
`TwsOrderRejectedError` with `.order_id`, FIX `FixOrderRejectedError` with
`.cl_ord_id`), and in `ibkit.errors` also `ConnectionError`,
`TimeoutError`, `InvalidArgumentError`, `GatewayError` (with `status`) and
the FIX errors `CancelRejectedError` (with `.request`),
`AllocationRejectedError`, `LogonError` and `NotConnectedError`. All derive
from `IbkitError`; `ConnectionError`, `TimeoutError` and
`InvalidArgumentError` also derive from the built-in `ConnectionError`,
`TimeoutError` and `ValueError`. They are the same kinds as in `@ibkit/node`.

### Coming from ib_async

The ib_async / ib_insync interface is in `ibkit.compat.ib_async`. Replace
`from ib_async import` with `from ibkit.compat.ib_async import`:

```python
from ibkit.compat.ib_async import IB, LimitOrder, Stock

ib = IB()
ib.connect('127.0.0.1', 7497, clientId=1)
aapl = Stock('AAPL', 'SMART', 'USD')
ib.qualifyContracts(aapl)
trade = ib.placeOrder(aapl, LimitOrder('BUY', 100, 150.0))
```

Method names, argument names, contract and order classes, `Trade`, `Ticker`,
`BarDataList`, order conditions and events keep their ib_async names, and the
`...Async` coroutines are there too. Differences:

- Fields of `Trade` and `Ticker` are read from the Rust core on access. They
  are always current; there is no stale copy.
- Sizes are floats (as in ib_async). `Order.usePriceMgmtAlgo` defaults to `None`
  (IB's default) instead of `False`.
- A blocking call inside a running event loop emits a `RuntimeWarning`; await
  the `...Async` method instead (in a notebook, call `util.startLoop()` first).

## Rust quick start

```rust
use ibkit::{Client, Order, Side, TradeStatus};

#[tokio::main]
async fn main() -> ibkit::Result<()> {
    let ib = Client::connect("127.0.0.1:7497").client_id(1).await?;
    let aapl = ib.contracts().stock("AAPL").await?;
    let quote = ib.market().quote(&aapl).await?;
    println!("bid {:?} ask {:?}", quote.bid, quote.ask);

    let trade = ib.orders().place(&aapl, Order::limit(Side::Buy, 100.0, 150.0))?;
    assert_eq!(trade.done().await?, TradeStatus::Filled);
    Ok(())
}
```

The ib_async-style engine is `ibkit::compat::ib_async::IB`.
`ibkit_tws::Client` is the low-level client: one method per TWS request
(`req_mkt_data`, `place_order`, ...) and a stream of `Incoming` messages, one
variant per server message.

## TWS protocol coverage

- Every request type and every server message type of the text protocol,
  and the protobuf protocol of server version 201 and newer, including the
  requests that exist only there (cancelContractData, cancelHistoricalTicks,
  reqConfig, updateConfig).
- The client announces server versions 157 (the ib_async minimum) to 226.
- Requests are throttled to 45 per second by default, like ib_async.

## Web API

`ibkit.web` is IBKR's Web API (the local Client Portal Gateway, OAuth 1.0a
or OAuth 2.0) over `ibkit_web::Client`. Every operation of IBKR's OpenAPI
documents is a method of a namespace; the namespaces and the frozen data
classes of `ibkit.web.models` are generated from the Rust code
(`scripts/gen_web.py`), and the Rust core sends every request, signs it and
keeps IBKR's rate limits.

```python
from ibkit import web

client = web.connect()  # the gateway at https://localhost:5000, after its login page
status = (
    client.session.status()
)  # models.BrokerageSessionStatus; authenticated: bool | None
accounts = client.accounts.list().accounts or ()
positions = client.portfolio.positions(accounts[0], 0)

order = web.models.SingleOrderSubmissionRequest(
    conid=265598, side='BUY', order_type='LMT', price=150.0, quantity=1, tif='DAY'
)
placed = client.orders.place_confirmed(accounts[0], orders=[order], max_replies=3)

with client.session.keep_alive(60):  # POST /tickle once a minute
    with client.stream() as messages:  # the WebSocket, with this session
        messages.subscribe_market_data(265598, ['31', '84', '86'])
        for message in messages:
            print(message.topic, message.args, message.data)
```

- Path parameters are positional; query parameters and bodies are
  keyword-only. Answers are data classes with snake_case fields, `None`
  where IBKR sent no value and `extra` for fields the spec does not list;
  an enum value that the spec does not list stays a plain `str`. A
  statement or a tax document can come back as a `web.WebFile` (content
  type and bytes).
- OAuth: `web.connect(oauth=web.OAuthConfig(...))` or
  `web.connect(oauth2=web.OAuth2Config(...))` starts the OAuth session, so
  the client is ready (third-party OAuth 1.0a without an access token yet
  starts none: get one with `client.auth.request_token()` and
  `access_token(...)`). `client.flex.statement(token, query_id)` reads a
  Flex query; `client.request(method, path, query=, body=)` and
  `client.gw_request(...)` send any other request.
- `client = await web.connect_async()` (or `async with
  web.connect_async() as client:`) gives the asyncio client with the same
  names: every call that sends a request is a coroutine, `async for` reads
  the stream.
- Errors: `web.HttpStatusError` (`.status`, `.body`), `web.DecodeError`
  (an answer that does not have its documented form),
  `web.WebOrderRejectedError` and `web.OAuthError`.

## FIX

`ibkit_fix` validates BodyLength and CheckSum, runs logon, heartbeats, test
requests, resend requests with SequenceReset-GapFill, sequence resets and
logout, and persists sequence numbers in memory or in a file.
`ibkit_fix::Client` (Python: `ibkit.fix`, above) is a logged-on session whose
orders are `Trade`s, with IB's order types and features typed in `IbOrder`
and `Extras`; `ibkit_fix::ib` builds the messages IB accepts from ibkit
contracts and orders. It connects over TCP or TLS and logs on again after a
drop.

## Performance

`cargo run --release -p ibkit-bench` on the development machine (Apple Silicon,
macOS); numbers vary by machine:

| Path                            | Throughput               |
| ------------------------------- | ------------------------ |
| decode TICK_PRICE               | 21.9 M msg/s (46 ns/msg) |
| decode EXECUTION_DATA           | 2.5 M msg/s              |
| encode PLACE_ORDER              | 4.8 M msg/s              |
| FIX parse ExecutionReport       | 7.7 M msg/s              |
| socket → decode → Ticker update | 10.9 M msg/s             |

For comparison, ib_async's decoder alone handles 2.05 M TICK_PRICE msg/s on
the same machine (Python 3.15, no ticker update).

## Development

```
just test        # cargo nextest run --workspace, then doctests
just test-stress # repeat the networked tests 30 times (finds races)
just py-test     # build the extension with maturin, run pytest
just test-all    # Rust and Python
just fmt         # format and lint everything (prek: rustfmt, clippy, ruff, oxfmt)
just bench       # throughput numbers
just gen-python-types   # regenerate python/ibkit/compat/ib_async/_types.py from the Rust types
```

Tests use [cargo-nextest](https://nexte.st) (`cargo install cargo-nextest`).
`.config/nextest.toml` kills a test that runs longer than 30 s, so a hung
network test fails instead of blocking the run; the `ci` profile writes
`target/nextest/ci/junit.xml`.

What the suite covers:

- Every TWS request type (81) and every server message type (84) has a wire
  vector; decoding must consume exactly the fields of each message, and gated
  layouts are also checked at server version 200.
- `place_order` layouts at server versions 157 to 200, handshake bytes,
  throttling, connection errors.
- End-to-end `IB` flows against an in-process fake TWS server
  (`ibkit_tws::testing`) that speaks the real wire protocol: startup sync,
  qualify, order fill with commission, cancel, reject, what-if, brackets,
  market data, snapshots, depth, tick-by-tick, historical and real time bars,
  P&L, scanner, account summary, timeouts and disconnects.
- FIX session recovery (resend with gap fill), test requests, logon and
  logout timeouts, rejects, sequence resets, TCP round trip, IB order mapping.
- Web API OAuth vectors (computed independently with Python's standard
  library), REST requests, error reporting, WebSocket topics.
- The Python package against the same fake TWS server and a fake FIX
  acceptor, sync and asyncio, and a test that the sync and async classes
  have the same names and parameters.

Nothing connects to IB.

## License

MIT
