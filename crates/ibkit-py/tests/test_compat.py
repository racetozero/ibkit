"""ib_async compatibility pieces: tick bar operators, util functions,
IBDefaults, OrderState.numeric, setTimeout, WSH subscriptions, IBC."""

from __future__ import annotations

import asyncio
import dataclasses
import datetime as dt
import math

from ibkit.compat.ib_async import (
    IB,
    IBC,
    ConnectionStats,
    Event,
    IBDefaults,
    LimitOrder,
    Stock,
    TickerUpdateEvent,
    WshEventData,
    util,
)
from ibkit.compat.ib_async._types import UNSET_DOUBLE, Order, TickData

T0 = dt.datetime(2026, 1, 2, tzinfo=dt.UTC)


@dataclasses.dataclass
class FakeTicker:
    ticks: list[TickData]
    time: dt.datetime = T0

    def midpoint(self) -> float:
        return 1.5


def trade_ticks(*pairs: tuple[float, float]) -> FakeTicker:
    return FakeTicker([TickData(T0, 4, p, s) for p, s in pairs])


def test_tick_and_volume_bars_aggregate_trades() -> None:
    ev = TickerUpdateEvent('updateEvent')
    tick_bars = ev.trades().tickbars(2)
    volume_bars = ev.trades().volumebars(10)
    done: list[int] = []
    tick_bars += lambda bars: done.append(len(bars))
    ev.emit(trade_ticks((10, 3), (12, 4)))
    ev.emit(trade_ticks((9, 5)))
    ev.emit(FakeTicker([TickData(T0, 1, 99, 1)]))  # bid tick: filtered out
    assert done == [1]
    first, second = tick_bars.bars
    assert (
        first.open,
        first.high,
        first.low,
        first.close,
        first.volume,
        first.count,
    ) == (10, 12, 10, 12, 7, 2)
    assert (second.open, second.count) == (9, 1)
    assert [(b.volume, b.count) for b in volume_bars.bars] == [(12, 3)]


def test_time_bars_follow_the_timer() -> None:
    ev = TickerUpdateEvent('updateEvent')
    timer = Event('timer')
    bars = ev.trades().timebars(timer)
    completed: list[object] = []
    bars += completed.append
    ev.emit(trade_ticks((5, 1)))  # before the first timer tick: ignored
    timer.emit(T0)
    ev.emit(trade_ticks((5, 1), (7, 2)))
    timer.emit(T0 + dt.timedelta(seconds=5))
    timer.emit(T0 + dt.timedelta(seconds=10))  # empty bar takes the last close
    assert [(b.open, b.high, b.close, b.volume) for b in completed] == [
        (5, 7, 7, 3),
        (7, 7, 7, 0),
    ]
    assert len(bars.bars) == 3


def test_midpoints_emit_once_per_update() -> None:
    ev = TickerUpdateEvent('updateEvent')
    got: list[tuple[object, ...]] = []
    ev.midpoints().connect(lambda *a: got.append(a))
    ev.emit(trade_ticks((1, 1), (2, 1)))
    ev.emit(FakeTicker([]))
    assert got == [(T0, 1.5, 0)]


def test_util_functions() -> None:
    assert util.formatSI(1234) == '1.23 k'
    assert util.formatSI(0.00012) == '120 u'
    assert util.formatSI(-5) == '-5 '
    stock = Stock('AAPL', 'SMART', 'USD')
    assert (
        util.dataclassRepr(stock)
        == "Stock(symbol='AAPL', secType='STK', exchange='SMART', currency='USD')"
    )
    assert util.tree([ConnectionStats(1.0, 2.0, 3, 4, 5, 6), dt.date(2026, 1, 2)]) == [
        {
            'startTime': 1.0,
            'duration': 2.0,
            'numBytesRecv': 3,
            'numBytesSent': 4,
            'numMsgRecv': 5,
            'numMsgSent': 6,
        },
        '2026-01-02',
    ]
    assert util.isnamedtupleinstance(ConnectionStats(0, 0, 0, 0, 0, 0))
    assert not util.isnamedtupleinstance((1, 2))
    start = dt.datetime.now(dt.UTC) + dt.timedelta(milliseconds=20)
    times = list(util.timeRange(start, start + dt.timedelta(milliseconds=50), 0.025))
    assert len(times) == 3
    fired: list[int] = []
    util.schedule(
        dt.datetime.now(dt.UTC) + dt.timedelta(milliseconds=10), fired.append, 1
    )
    util.run(asyncio.sleep(0.05))
    assert fired == [1]
    assert IB.run is util.run


def test_ibc_command() -> None:
    ibc = IBC(1030, gateway=True, tradingMode='paper', ibcPath='/opt/ibc', userid='me')
    assert ibc.command() == [
        '/opt/ibc/scripts/ibcstart.sh',
        '1030',
        '--gateway',
        '--mode=paper',
        '--ibc-path=/opt/ibc',
        '--user=me',
    ]


def test_defaults_stats_numeric_timeout_and_wsh(tws) -> None:
    ib = IB(
        defaults=IBDefaults(unset=None, timezone=dt.timezone(dt.timedelta(hours=-5)))
    )
    ib.RequestTimeout = 5
    ib.connect('127.0.0.1', tws.port, clientId=1)
    try:
        stats = ib.connectionStats()
        assert isinstance(stats, ConnectionStats) and stats.numMsgRecv > 0

        ticker = ib.reqMktData(Stock('AAPL', 'SMART', 'USD'), snapshot=True)
        ib.sleep(0.3)
        assert ticker.bid == 150.25
        assert ticker.halted is None  # never sent: IBDefaults.unset

        state = ib.whatIfOrder(
            Stock('WHATIF', 'SMART', 'USD'), LimitOrder('BUY', 1, 1.0)
        )
        numeric = state.numeric()
        assert (
            numeric.initMarginChange,
            numeric.initMarginBefore,
            numeric.commission,
        ) == (2500.5, None, 1.5)
        assert state.formatted().initMarginChange == '2,500.50'

        trade = ib.placeOrder(
            Stock('AAPL', 'SMART', 'USD'), LimitOrder('BUY', 100, 150.0)
        )
        ib.sleep(0.2)
        assert trade.log[0].time.utcoffset() == dt.timedelta(hours=-5)

        idle: list[float] = []
        ib.timeoutEvent += idle.append
        ib.setTimeout(0.2)
        ib.sleep(0.6)
        assert len(idle) == 1 and idle[0] >= 0.2

        meta: list[str] = []
        events: list[str] = []
        ib.wshMetaEvent += meta.append
        ib.wshEvent += events.append
        ib.reqWshMetaData()
        ib.reqWshEventData(WshEventData(conId=8314))
        ib.sleep(0.3)
        assert (meta, events) == (['{"meta":1}'], ['{"event":8314}'])
        ib.cancelWshMetaData()
        ib.cancelWshEventData()
    finally:
        ib.disconnect()


def test_ib_against_a_protobuf_server() -> None:
    from ibkit import _ibkit

    pb = _ibkit.FakeTws.protobuf
    seen: list[str] = []

    def responder(req: list[str]) -> list[list[str]]:
        seen.append(req[0])
        if len(req) < 3 or req[1] != 'protobuf':
            return []
        msg_id, hex_body = req[0], req[2]
        if msg_id == '61':
            position = {
                'account': 'DU1',
                'contract': {'conId': 8314, 'symbol': 'IBM', 'secType': 'STK'},
                'position': '10',
                'avgCost': 120.5,
            }
            return [pb(61, 'Position', position), pb(62, 'PositionEnd', {})]
        if msg_id == '5':
            return [pb(53, 'OpenOrdersEnd', {})]
        if msg_id == '99':
            return [pb(102, 'CompletedOrdersEnd', {})]
        if msg_id == '6':
            return [pb(54, 'AccountDataEnd', {'accountName': 'DU1'})]
        if msg_id == '76':
            req_id = _ibkit.FakeTws.parse('AccountUpdatesMultiRequest', hex_body)[
                'reqId'
            ]
            return [pb(74, 'AccountUpdateMultiEnd', {'reqId': req_id})]
        if msg_id == '7':
            req_id = _ibkit.FakeTws.parse('ExecutionRequest', hex_body)['reqId']
            return [pb(55, 'ExecutionDetailsEnd', {'reqId': req_id})]
        if msg_id == '49':
            return [pb(49, 'CurrentTime', {'currentTime': 1767225600})]
        if msg_id == '108':
            req_id = _ibkit.FakeTws.parse('ConfigRequest', hex_body)['reqId']
            return [
                pb(
                    110,
                    'ConfigResponse',
                    {'reqId': req_id, 'lockAndExit': {'autoLogoffTime': '11:45 PM'}},
                )
            ]
        return []

    server = _ibkit.FakeTws(226, 1000, 'DU1', responder)
    ib = IB()
    ib.RequestTimeout = 5
    try:
        ib.connect('127.0.0.1', server.port, clientId=1, raiseSyncErrors=True)
        assert ib.client.serverVersion() == 226
        assert [(p.contract.symbol, p.position) for p in ib.positions()] == [
            ('IBM', 10.0)
        ]
        assert ib.reqCurrentTime() == dt.datetime(2026, 1, 1, tzinfo=dt.UTC)
        assert ib.reqConfig()['lockAndExit'] == {'autoLogoffTime': '11:45 PM'}
        assert {'61', '5', '7', '108'} <= set(seen)
    finally:
        ib.disconnect()
        server.close()


def test_compete_offset_keeps_the_ib_async_float() -> None:
    # The core sends null, a number or "upToMid"; ib_async code reads a float.
    assert Order().competeAgainstBestOffset == UNSET_DOUBLE
    for wire, expected in ((None, UNSET_DOUBLE), ('upToMid', math.inf), (0.02, 0.02)):
        order = util.from_dict('Order', {'competeAgainstBestOffset': wire})
        assert order.competeAgainstBestOffset == expected
