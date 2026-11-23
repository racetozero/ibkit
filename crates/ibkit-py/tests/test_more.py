"""More end-to-end and unit tests of the Python package."""

from __future__ import annotations

import asyncio
import datetime as dt
import http.server
import json
import threading

import pytest
from ibkit.compat.ib_async import (
    IB,
    Event,
    LimitOrder,
    MarketOrder,
    OrderStatus,
    Stock,
    util,
)


def connect(tws) -> IB:
    ib = IB()
    ib.RequestTimeout = 5
    ib.connect('127.0.0.1', tws.port, clientId=1)
    return ib


def test_cancel_order(tws):
    ib = connect(tws)
    cancelled = []
    trade = ib.placeOrder(
        Stock('MSFT', 'SMART', 'USD', conId=272093), LimitOrder('BUY', 100, 150.0)
    )
    trade.cancelledEvent += cancelled.append
    for _ in ib.loopUntil(lambda: trade.orderStatus.status == 'Submitted', timeout=5):
        pass
    ib.cancelOrder(trade.order)
    assert trade.orderStatus.status in (
        OrderStatus.PendingCancel,
        OrderStatus.Cancelled,
    )
    for _ in ib.loopUntil(lambda: cancelled, timeout=5):
        pass
    assert trade.orderStatus.status == OrderStatus.Cancelled
    assert cancelled == [trade]


def test_rejected_order_emits_error_and_cancels(tws):
    ib = connect(tws)
    errors = []
    ib.errorEvent += lambda reqId, code, msg, contract: errors.append(code)
    trade = ib.placeOrder(Stock('REJ', 'SMART', 'USD'), MarketOrder('BUY', 1))
    for _ in ib.loopUntil(lambda: errors, timeout=5):
        pass
    assert errors == [201]
    assert trade.orderStatus.status == 'Cancelled'
    assert trade.log[-1].errorCode == 201


def test_what_if_and_bracket(tws):
    ib = connect(tws)
    state = ib.whatIfOrder(Stock('WHATIF', 'SMART', 'USD'), LimitOrder('BUY', 1, 1.0))
    assert (state.initMarginChange, state.commission) == ('2500.5', 1.5)
    parent, tp, sl = ib.bracketOrder('BUY', 10, 100.0, 110.0, 95.0, tif='GTC')
    assert tp.parentId == sl.parentId == parent.orderId
    assert (parent.transmit, sl.transmit, sl.orderType, tp.tif) == (
        False,
        True,
        'STP',
        'GTC',
    )


def test_depth_snapshot_and_keep_up_to_date_bars(tws):
    ib = connect(tws)
    aapl = Stock('AAPL', 'SMART', 'USD', conId=265598)
    ticker = ib.reqMktDepth(aapl)
    for _ in ib.loopUntil(lambda: ticker.domAsks, timeout=5):
        pass
    assert (ticker.domBids[0].price, ticker.domAsks[0].price) == (150.25, 150.5)
    [snap] = ib.reqTickers(aapl)
    assert snap.last == 150.4
    updates = []
    ib.barUpdateEvent += lambda b, new: updates.append(new)
    bars = ib.reqHistoricalData(
        aapl, '', '2 D', '1 day', 'TRADES', True, keepUpToDate=True
    )
    for _ in ib.loopUntil(lambda: len(bars) == 3, timeout=5):
        pass
    assert bars[-1].date == dt.date(2026, 1, 6)
    assert updates == [True]
    ib.cancelHistoricalData(bars)


def test_disconnect_emits_event(tws):
    ib = connect(tws)
    seen = []
    ib.disconnectedEvent += lambda: seen.append(True)
    ib.disconnect()
    assert seen == [True]
    assert not ib.isConnected()
    assert ib.positions(), 'cached state stays readable, like ib_async'
    with pytest.raises(ConnectionError):
        ib.reqCurrentTime()


def test_event_handlers_and_await():
    ev = Event('x')
    got = []
    ev += got.append
    ev += got.append
    ev.emit(1)
    assert got == [1]
    ev -= got.append
    ev.emit(2)
    assert got == [1]

    async def main() -> object:
        asyncio.get_running_loop().call_later(0.01, ev.emit, 'done')
        return await ev

    assert asyncio.run(main()) == 'done'


def test_ib_datetime_helpers():
    assert util.parseIBDatetime('20260102') == dt.date(2026, 1, 2)
    assert util.parseIBDatetime('20260102 10:00:00') == dt.datetime(2026, 1, 2, 10)
    assert util.parseIBDatetime('20260102-10:00:00').tzinfo == dt.UTC
    assert util.parseIBDatetime('20260102 10:00:00 US/Eastern').tzinfo is not None
    assert util.parseIBDatetime('1767225600') == dt.datetime(2026, 1, 1, tzinfo=dt.UTC)
    assert (
        util.formatIBDatetime(dt.datetime(2026, 1, 2, 10, tzinfo=dt.UTC))
        == '20260102-10:00:00'
    )
    assert util.formatIBDatetime(dt.date(2026, 1, 2)) == '20260102 23:59:59'
    assert util.formatIBDatetime('') == ''


def test_low_level_client_sends_any_request_and_receives_typed_messages(tws):
    from ibkit.compat.ib_async import Client, Wrapper

    client = Client.connect('127.0.0.1', tws.port, clientId=2)
    assert client.serverVersion() == 178
    assert client.getAccounts() == ['DU123456']

    class W(Wrapper):
        def __init__(self) -> None:
            self.times: list[int] = []
            self.ids: list[int] = []

        def currentTime(self, fields: dict) -> None:
            self.times.append(fields['time'])

        def nextValidId(self, fields: dict) -> None:
            self.ids.append(fields['orderId'])

    w = W()
    client.reqCurrentTime()
    client.run(w, timeout=5, until=lambda: w.times)
    assert w.times == [1767225600]
    assert w.ids == [1000], 'messages received during connect are delivered too'
    client.reqMktData(
        client.getReqId(),
        Stock('AAPL', 'SMART', 'USD', conId=265598),
        '',
        False,
        False,
        [],
    )
    names = {n for n, _ in client.messages(2.0)}
    assert {'tickPrice', 'tickSize'} <= names
    with pytest.raises(ValueError, match='contract is not valid'):
        client.reqMktData(1, {'conId': 'x'}, '', False, False, [])
    client.disconnect()


def test_ib_client_shares_the_connection_and_message_events(tws):
    ib = IB()
    ib.EmitMessages = True
    ib.RequestTimeout = 5
    seen = []
    ib.messageEvent += lambda name, fields: seen.append((name, fields))
    ib.connect('127.0.0.1', tws.port, clientId=1)
    ib.client.reqCurrentTime()
    for _ in ib.loopUntil(lambda: any(n == 'currentTime' for n, _ in seen), timeout=5):
        pass
    assert ('currentTime', {'time': 1767225600}) in seen
    with pytest.raises(ValueError, match='shares an IB connection'):
        ib.client.messages(0)
