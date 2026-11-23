"""Type checks of the public API as a user sees it. Pyright checks this file
(CI: ``pyright tests/typing_check.py``) against the installed package; it is
not a pytest module and never runs."""

# An ignore comment that pyright does not need is an error: the lines with
# one show that pyright refuses that use.
# pyright: reportUnnecessaryTypeIgnoreComment=true

from __future__ import annotations

import datetime as dt
from typing import assert_type

import ibkit
from ibkit import (
    AccountUpdate,
    AmbiguousContractError,
    AsyncClient,
    AsyncQuoteStream,
    AsyncTrade,
    Halt,
    IbkitError,
    OrderRejectedError,
    Quote,
    RequestError,
    TradeStatus,
    TradeUpdate,
    web,
)
from ibkit import CommissionReport as NewCommissionReport
from ibkit import Contract as NewContract
from ibkit import Order as NewOrder
from ibkit.compat.ib_async import (
    IB,
    AccountValue,
    BarDataList,
    CommissionReport,
    Contract,
    ContractDetails,
    Fill,
    OptionComputation,
    PortfolioItem,
    Position,
    Stock,
    Ticker,
    Trade,
)
from ibkit.compat.ib_async.event import Event
from ibkit.errors import ConnectionError as IbkitConnectionError
from ibkit.gateway import Control, ErrorCode, GatewayClient, State
from ibkit.gateway import Event as GatewayEvent


async def ib_api(ib: IB) -> None:
    assert_type(ib.orderStatusEvent, Event[Trade])
    assert_type(ib.execDetailsEvent, Event[Trade, Fill])
    assert_type(ib.commissionReportEvent, Event[Trade, Fill, CommissionReport])
    assert_type(ib.pendingTickersEvent, Event[set[Ticker]])
    assert_type(ib.errorEvent, Event[int, int, str, Contract | None])
    assert_type(await ib.orderStatusEvent, Trade)
    assert_type(await ib.execDetailsEvent, tuple[Trade, Fill])

    def on_fill(trade: Trade, fill: Fill) -> None: ...

    ib.execDetailsEvent += on_fill
    assert_type(ib.positions(), list[Position])
    assert_type(ib.portfolio(), list[PortfolioItem])
    assert_type(ib.accountValues(), list[AccountValue])
    assert_type(ib.fills(), list[Fill])
    aapl = Stock('AAPL', 'SMART', 'USD')
    assert_type(ib.reqContractDetails(aapl), list[ContractDetails])
    assert_type(await ib.reqContractDetailsAsync(aapl), list[ContractDetails])
    assert_type(await ib.qualifyContractsAsync(aapl), list[Contract])
    assert_type(
        await ib.qualifyContractsAsync(aapl, returnAll=True), list[Contract | None]
    )
    assert_type(await ib.reqCurrentTimeInMillisAsync(), int)
    ticker = ib.reqMktData(aapl)
    assert_type(ticker, Ticker)
    assert_type(ticker.bid, float)
    assert_type(ticker.time, dt.datetime | None)
    assert_type(ticker.contract, Contract)
    assert_type(ticker.modelGreeks, OptionComputation | None)
    bars = ib.reqHistoricalData(aapl, '', '1 D', '1 hour', 'TRADES', True)
    assert_type(bars, BarDataList)
    assert_type(bars.updateEvent, Event[BarDataList, bool])
    trade = ib.placeOrder(aapl, ib.bracketOrder('BUY', 1, 1, 2, 0.5).parent)
    assert_type(trade.fillEvent, Event[Trade, Fill])


def errors(error: Exception) -> None:
    if isinstance(error, RequestError):
        assert_type(error.code, int)
    assert isinstance(IbkitConnectionError('x'), ConnectionError)
    assert isinstance(IbkitConnectionError('x'), IbkitError)


async def gateway(gw: GatewayClient) -> None:
    status = gw.status()
    assert_type(status['state'], State)
    assert_type(status['last_start_result']['error_code'], ErrorCode)
    recovery = status['recovery']
    if recovery is not None and recovery['phase'] == 'blocked':
        assert_type(recovery['reason'], ErrorCode)
    gw.control(Control.RECONNECT_ACCOUNT)
    async for event in await gw.eventsAsync():
        assert_type(event, GatewayEvent)
        if event['event'] == 'state_changed':
            assert_type(event['state'], State)
    assert_type(gw.config()['api_port'], int)


async def web_api(client: web.Client, aclient: web.AsyncClient) -> None:
    assert_type(client.session.status().authenticated, bool | None)
    assert_type(await aclient.session.status(), web.models.BrokerageSessionStatus)
    placed = client.orders.place('U1', orders=[])
    assert_type(placed, web.models.OrdersPlaceResponse)
    with client.stream() as messages:
        for message in messages:
            assert_type(message, web.WebMessage)


def sdk() -> None:
    with ibkit.connect() as ib:
        aapl = ib.contracts.stock('AAPL')
        assert_type(aapl, NewContract)
        quote = ib.market.quote(aapl)
        assert_type(quote.bid, float | None)
        assert_type(quote.mid, float | None)
        with ib.market.stream(aapl) as quotes:
            for q in quotes:
                assert_type(q, Quote)
        trade = ib.orders.place(aapl, NewOrder.limit('buy', 100, 150.0))
        assert_type(trade.wait(timeout=5), TradeStatus)
        assert_type(trade.fills[0].commission_report, NewCommissionReport | None)
        assert_type(quote.halted, Halt | None)
        assert_type(ib.is_connected, bool)
        for update in trade.updates():
            assert_type(update, TradeUpdate)
        trade.modify(limit_price=149.5, good_till_date='20260102 15:00:00 UTC')
        trade.modify(lmt_price=149.5)  # pyright: ignore[reportCallIssue]
        for update in ib.account.updates():
            assert_type(update, AccountUpdate)


async def sdk_async(error: Exception) -> None:
    async with ibkit.connect_async() as ib:
        assert_type(ib, AsyncClient)
        aapl = await ib.contracts.resolve(NewContract.stock('AAPL'))
        quotes = ib.market.stream(aapl)
        assert_type(quotes, AsyncQuoteStream)
        async for q in quotes:
            assert_type(q, Quote)
        trade = ib.orders.place(aapl, NewOrder.market('sell', 1))
        assert_type(trade, AsyncTrade)
        assert_type(await trade.wait(), TradeStatus)
    if isinstance(error, AmbiguousContractError):
        assert_type(error.candidates, list[NewContract])
    if isinstance(error, OrderRejectedError):
        assert_type(error.code, int)
        assert_type(error.reason, str)
