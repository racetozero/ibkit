"""The ibkit.fix API (sync and asyncio) against a fake IB FIX acceptor, with
the scenarios of crates/ibkit-fix/tests/client.rs."""

from __future__ import annotations

import _thread
import asyncio
import dataclasses
import inspect
import itertools
import math
import socket
import subprocess
import threading
import time
from collections.abc import Callable, Iterator
from concurrent.futures import Future, ThreadPoolExecutor
from pathlib import Path
from typing import TypeVar

import ibkit.errors
import pytest
from ibkit import _ibkit, fix
from ibkit.fix import (
    AdjustableStop,
    AdjustedStopLimit,
    Algo,
    AlgoWindow,
    Allocation,
    AllocationRejectedError,
    AllocStatus,
    AuctionStrategy,
    CancelRejectedError,
    Capacity,
    ConditionAction,
    Contract,
    Decider,
    ExemptReason,
    ExerciseType,
    Extras,
    Hedge,
    Hkidr,
    Leg,
    Mifir,
    OcaType,
    Order,
    OrderRejectedError,
    PegBest,
    PegChange,
    PegToBenchmark,
    PriceCondition,
    RiskAversion,
    ShortSale,
    SmartStrategy,
    TradeStatus,
    TradeUpdate,
    Trail,
    TriggerMethod,
    Urgency,
    Volatility,
    VolatilityPeriod,
    VolatilityReference,
)
from ibkit.models import _layout, from_wire, wire

T = TypeVar('T')
Fields = list[tuple[int, str]]
AAPL = Contract(symbol='AAPL', sec_type='STK', exchange='SMART', currency='USD')


@pytest.fixture
def ib() -> Iterator[_ibkit.FakeFix]:
    server = _ibkit.FakeFix()
    yield server
    server.close()


@pytest.fixture
def pool() -> Iterator[ThreadPoolExecutor]:
    """Runs the blocking calls that wait for the fake IB's answer."""
    with ThreadPoolExecutor() as executor:
        yield executor


def connect(ib: _ibkit.FakeFix) -> fix.Client:
    return fix.connect(
        '127.0.0.1', ib.port, sender_comp_id='CLIENT', account='U1', request_timeout=5
    )


def next_message(ib: _ibkit.FakeFix) -> tuple[str, dict[int, str], Fields]:
    """The next message from the client: its type, its tags (the last value
    of a repeated tag) and its fields in order."""
    message = ib.next(5)
    assert message is not None, 'no message from the client within 5 s'
    msg_type, fields = message
    return msg_type, dict(fields), fields


def setting(fields: Fields, changes: dict[int, object]) -> Fields:
    """``fields`` with each tag of ``changes`` set (replaced or added)."""
    out = [(t, str(changes[t]) if t in changes else v) for t, v in fields]
    return out + [(t, str(v)) for t, v in changes.items() if t not in dict(fields)]


def report(
    cl_ord_id: str, exec_type: str, ord_status: str, cum: float, leaves: float
) -> Fields:
    """An ExecutionReport with ExecType 150 and OrdStatus 39."""
    return [
        (37, 'IB1'), (11, cl_ord_id), (17, '0'), (20, '0'), (150, exec_type),
        (39, ord_status), (55, 'AAPL'), (54, '1'), (38, '100'), (14, str(cum)),
        (151, str(leaves)), (6, '0'), (32, '0'), (31, '0'),
    ]  # fmt: skip


def fill(
    cl_ord_id: str, exec_id: str, shares: float, price: float, cum: float, avg: float
) -> Fields:
    done = cum >= 100
    status = '2' if done else '1'
    changes: dict[int, object] = {
        17: exec_id,
        32: shares,
        31: price,
        6: avg,
        30: 'NASDAQ',
    }
    return setting(report(cl_ord_id, status, status, cum, 100 - cum), changes)


# ---- orders ----------------------------------------------------------------------


def test_a_placed_order_fills_and_is_done(ib: _ibkit.FakeFix) -> None:
    with connect(ib) as client:
        assert client.is_connected and client.account == 'U1'
        trade = client.orders.place(AAPL, Order.limit('buy', 100, 150))
        assert trade.status is TradeStatus.PENDING_SUBMIT
        msg_type, d, _ = next_message(ib)
        assert msg_type == 'D'
        assert (d[1], d[54], d[38], d[40], d[44]) == ('U1', '1', '100', '2', '150')
        assert trade.cl_ord_id == d[11]

        ib.send('8', report(d[11], '0', '0', 0, 100))
        ib.send('8', fill(d[11], 'E1', 40, 150, 40, 150))
        ib.send('8', fill(d[11], 'E2', 60, 150.5, 100, 150.3))
        assert trade.wait(timeout=5) is TradeStatus.FILLED
        assert (trade.filled, trade.remaining, trade.avg_fill_price) == (100, 0, 150.3)
        assert trade.order_id == 'IB1'
        assert [(f.exec_id, f.shares, f.price, f.market) for f in trade.fills] == [
            ('E1', 40, 150, 'NASDAQ'),
            ('E2', 60, 150.5, 'NASDAQ'),
        ]
        assert trade.reports[-1].ord_status == '2'
        assert trade.order.lmt_price == 150 and trade.contract.symbol == 'AAPL'

        seen = [
            u.status if u.type is TradeUpdate.STATUS else u.fill and u.fill.exec_id
            for u in trade.updates()
        ]
        assert seen == [TradeStatus.SUBMITTED, 'E1', 'E2', TradeStatus.FILLED]
        assert client.orders.open() == []


def test_a_rejected_order_raises_with_ibs_reason(ib: _ibkit.FakeFix) -> None:
    with connect(ib) as client:
        trade = client.orders.place(AAPL, Order.limit('buy', 100, 150))
        _, d, _ = next_message(ib)
        rejected = setting(
            report(d[11], '8', '8', 0, 0), {103: 1, 58: 'Unknown contract'}
        )
        ib.send('8', rejected)
        with pytest.raises(OrderRejectedError) as info:
            trade.wait(timeout=5)
        assert (info.value.cl_ord_id, info.value.code, info.value.reason) == (
            d[11],
            1,
            'Unknown contract',
        )
        assert str(info.value).startswith(f'IB rejected order {d[11]}')
        assert trade.status is TradeStatus.CANCELLED
        with pytest.raises(ibkit.errors.TimeoutError, match='not done after'):
            client.orders.place(AAPL, Order.market('sell', 1)).wait(timeout=0.1)


def cancel_reject(cl_ord_id: str, orig: str, response_to: int, text: str) -> Fields:
    return [(37, 'IB1'), (11, cl_ord_id), (41, orig), (39, '0'), (102, '0'), (434, str(response_to)), (58, text)]  # fmt: skip


def test_modify_pause_and_cancel(ib: _ibkit.FakeFix, pool: ThreadPoolExecutor) -> None:
    with connect(ib) as client:
        trade = client.orders.place(AAPL, Order.limit('buy', 100, 150))
        _, d, _ = next_message(ib)
        first = d[11]
        ib.send('8', report(first, '0', '0', 0, 100))

        modify = pool.submit(lambda: trade.modify(lmt_price=151))
        msg_type, g, _ = next_message(ib)
        assert (msg_type, g[41], g[44]) == ('G', first, '151')
        second = g[11]
        ib.send('8', setting(report(second, '5', '5', 0, 100), {41: first}))
        modify.result(5)
        assert trade.cl_ord_id == second and trade.order.lmt_price == 151

        refused = pool.submit(lambda: trade.modify(lmt_price=152))
        _, g, _ = next_message(ib)
        ib.send('9', cancel_reject(g[11], second, 2, 'Invalid modification'))
        with pytest.raises(CancelRejectedError) as info:
            refused.result(5)
        assert (info.value.request, info.value.reason) == (
            'modify',
            'Invalid modification',
        )
        assert trade.order.lmt_price == 151

        pause = pool.submit(trade.pause)
        _, g, _ = next_message(ib)
        assert g[6521] == '1'
        paused = g[11]
        ib.send('8', report(paused, '0', '0', 0, 100))
        pause.result(5)
        assert trade.order.deactivate

        resume = pool.submit(trade.resume)
        _, g, _ = next_message(ib)
        assert g.get(6521, '0') == '0'
        resumed = g[11]
        ib.send('8', report(resumed, '0', '0', 0, 100))
        resume.result(5)

        cancel = pool.submit(trade.cancel)
        msg_type, f, _ = next_message(ib)
        assert (msg_type, f[41], f[1], f[54], f[38]) == ('F', resumed, 'U1', '1', '100')
        ib.send('9', cancel_reject(f[11], resumed, 1, 'Order in pending state'))
        with pytest.raises(CancelRejectedError) as info:
            cancel.result(5)
        assert info.value.request == 'cancel'

        cancel = pool.submit(trade.cancel)
        _, f, _ = next_message(ib)
        ib.send('8', setting(report(f[11], '4', '4', 0, 0), {41: resumed}))
        cancel.result(5)
        assert trade.wait(timeout=5) is TradeStatus.CANCELLED
        assert len(trade.cl_ord_ids) == 7


def test_status_lists_every_open_order_and_refresh(
    ib: _ibkit.FakeFix, pool: ThreadPoolExecutor
) -> None:
    with connect(ib) as client:
        trade = client.orders.place(AAPL, Order.limit('buy', 100, 150))
        _, d, _ = next_message(ib)
        ib.send('8', report(d[11], '0', '0', 0, 100))

        status = pool.submit(client.orders.status)
        msg_type, h, _ = next_message(ib)
        assert (msg_type, h[1], h[11]) == ('H', 'U1', '*')
        ib.send('8', setting(report(d[11], '0', '0', 0, 100), {20: 3}))
        other = setting(
            report('TWS7', '0', '0', 0, 5),
            {20: 3, 55: 'MSFT', 54: 2, 38: 5, 40: 2, 44: 300, 15: 'USD'},
        )
        ib.send('8', other)
        ib.send('8', setting(report('*', '0', '0', 0, 0), {20: 3}))
        mine, tws = status.result(5)
        assert mine.cl_ord_id == d[11]
        assert (tws.contract.symbol, tws.order.action, tws.order.order_type) == (
            'MSFT',
            'SELL',
            'LMT',
        )

        refresh = pool.submit(trade.refresh)
        _, h, _ = next_message(ib)
        assert h[11] == d[11]
        ib.send('8', setting(fill(d[11], '0', 0, 0, 20, 150), {20: 3}))
        assert refresh.result(5) is TradeStatus.SUBMITTED
        assert trade.filled == 20 and trade.fills == []


def option(strike: float) -> Contract:
    return Contract(symbol='AAPL', sec_type='OPT', last_trade_date_or_contract_month='20261218', strike=strike, right='C', multiplier='100', exchange='SMART', currency='USD')  # fmt: skip


def test_a_combo_is_placed_modified_and_cancelled(
    ib: _ibkit.FakeFix, pool: ThreadPoolExecutor
) -> None:
    combo = Contract(symbol='AAPL', sec_type='BAG', exchange='SMART', currency='USD')
    legs = [Leg(option(200), fix.Side.BUY, 1), Leg(option(210), fix.Side.SELL, 1)]
    with connect(ib) as client:
        trade = client.orders.place_combo(combo, legs, Order.limit('buy', 1, 0.8))
        msg_type, ab, fields = next_message(ib)
        assert (msg_type, ab[555]) == ('AB', '2')
        assert [v for t, v in fields if t == 624] == ['1', '2']
        ib.send('8', setting(report(ab[11], '0', '0', 0, 1), {442: 3}))

        modify = pool.submit(
            lambda: trade.modify(total_quantity=2),
        )
        msg_type, ac, _ = next_message(ib)
        assert (msg_type, ac[41], ac[38]) == ('AC', ab[11], '2')
        ib.send('8', report(ac[11], '5', '5', 0, 2))
        modify.result(5)

        ib.send('8', setting(fill(ac[11], 'L1', 1, 5, 1, 5), {442: 2, 654: 1}))
        cancel = pool.submit(trade.cancel)
        msg_type, f, _ = next_message(ib)
        assert (msg_type, f[167]) == ('F', 'MULTILEG')
        ib.send('8', report(f[11], '4', '4', 0, 0))
        cancel.result(5)
        [leg] = trade.fills
        assert (leg.leg, trade.filled) == ('1', 0)


def test_preview_returns_margin_and_commission(
    ib: _ibkit.FakeFix, pool: ThreadPoolExecutor
) -> None:
    with connect(ib) as client:
        preview = pool.submit(
            lambda: client.orders.preview(AAPL, Order.limit('buy', 100, 150))
        )
        _, d, _ = next_message(ib)
        assert d[6091] == '1'
        what_if = {
            20: 3,
            6091: 1,
            6092: 21603.94,
            6093: 11571.19,
            6094: 6000329.05,
            6190: 'USD',
        }
        ib.send('8', setting(report(d[11], 'A', 'A', 0, 100), what_if))
        w = preview.result(5)
        assert (w.init_margin, w.maint_margin, w.equity_with_loan) == (
            21603.94,
            11571.19,
            6000329.05,
        )
        assert client.orders.open() == []

        refused = pool.submit(
            lambda: client.orders.preview(AAPL, Order.market('buy', 1))
        )
        _, d, _ = next_message(ib)
        ib.send(
            '8',
            setting(report(d[11], '8', '8', 0, 0), {20: 3, 58: 'Over credit limit'}),
        )
        with pytest.raises(OrderRejectedError, match='Over credit limit'):
            refused.result(5)


def ack(alloc_id: str, status: int, *more: tuple[int, object]) -> Fields:
    return [(70, alloc_id), (75, '20261123'), (87, str(status))] + [
        (t, str(v)) for t, v in more
    ]


def test_allocations_wait_for_the_ack_and_stream_later_acks(
    ib: _ibkit.FakeFix, pool: ThreadPoolExecutor
) -> None:
    allocation = Allocation(
        AAPL, 'BUY', 100, 150.5, '20261123', (('BRK1', 60), ('BRK2', 40))
    )
    with connect(ib) as client:
        acks = client.allocations.acks()
        send = pool.submit(lambda: client.allocations.send(allocation))
        msg_type, j, fields = next_message(ib)
        assert (msg_type, j[53], j[75]) == ('J', '100', '20261123')
        assert [v for t, v in fields if t == 79] == ['BRK1', 'BRK2']
        ib.send('P', ack(j[70], 3))
        received = send.result(5)
        assert (received.alloc_id, received.status) == (j[70], AllocStatus.RECEIVED)
        ib.send('P', ack(j[70], 0))
        later = iter(acks)
        assert next(later).status is AllocStatus.RECEIVED
        assert next(later).status is AllocStatus.ACCEPTED
        acks.close()

        replace = pool.submit(lambda: client.allocations.replace(j[70], allocation))
        _, r, _ = next_message(ib)
        assert r[72] == j[70]
        ib.send('P', ack(r[70], 1, (88, 7), (58, 'after the deadline')))
        with pytest.raises(AllocationRejectedError) as info:
            replace.result(5)
        assert (info.value.code, info.value.reason) == (7, 'after the deadline')

        cancel = pool.submit(lambda: client.allocations.cancel(j[70], allocation))
        _, c, _ = next_message(ib)
        assert c[71] == '2'
        ib.send('P', ack(c[70], 3))
        assert cancel.result(5).status is AllocStatus.RECEIVED


def test_feeds_and_raw_messages(ib: _ibkit.FakeFix) -> None:
    with connect(ib) as client:
        bulletins, reports, messages = (
            client.bulletins(),
            client.reports(),
            client.messages(),
        )
        news = [(61, '1'), (148, 'Exchange halted'), (6143, '42'), (207, 'ALL')]
        ib.send('B', news)
        ib.send('8', report('TWS9', '0', '0', 0, 5))
        with bulletins:
            b = next(iter(bulletins))
        assert (b.urgency, b.headline, b.daily_new_id, b.exchange) == (
            Urgency.FLASH,
            'Exchange halted',
            '42',
            'ALL',
        )
        with reports:
            r = next(iter(reports))
        assert (r.cl_ord_id, r.leaves_qty, r.what_if.init_margin) == ('TWS9', 5, None)
        with messages:
            kinds = [m.msg_type for m in itertools.islice(messages, 2)]
        assert kinds == ['B', '8']

        client.send('H', [(11, '*'), (1, 'U1'), (54, 1)])
        msg_type, h, _ = next_message(ib)
        assert (msg_type, h[11], h[54]) == ('H', '*', '1')


def test_exercise_sends_the_exercise_tags(ib: _ibkit.FakeFix) -> None:
    fop = Contract(symbol='ES', sec_type='FOP', last_trade_date_or_contract_month='202612', strike=6000, right='C', exchange='CME', currency='USD')  # fmt: skip
    with fix.connect(
        '127.0.0.1',
        ib.port,
        sender_comp_id='CLIENT',
        account='U1',
        sender_location_id='US,NY',
        request_timeout=5,
    ) as client:
        trade = client.orders.exercise(
            fop, Order.market('buy', 1).cme(False, 'OP1'), ExerciseType.EXERCISE
        )
        _, d, _ = next_message(ib)
        assert (d[6809], d[8012], d[142], d[167]) == ('1', '0', 'US,NY', 'FOP')
        ib.send('8', setting(fill(d[11], 'X1', 1, 0, 100, 0), {30: 'OCC'}))
        assert trade.wait(timeout=5) is TradeStatus.FILLED
        assert trade.fills[0].market == 'OCC'


def test_busted_and_corrected_fills_are_updates(ib: _ibkit.FakeFix) -> None:
    with connect(ib) as client:
        trade = client.orders.place(AAPL, Order.limit('buy', 100, 150))
        _, d, _ = next_message(ib)
        updates = trade.updates()
        ib.send('8', fill(d[11], 'E1', 40, 150, 40, 150))
        ib.send('8', fill(d[11], 'E2', 10, 150, 50, 150))
        ib.send('8', setting(fill(d[11], 'E3', 40, 149, 40, 149), {20: 2, 19: 'E1'}))
        ib.send('8', setting(fill(d[11], 'E4', 0, 0, 40, 149), {20: 1, 19: 'E2'}))
        seen = [
            u for u in itertools.islice(updates, 5) if u.type is not TradeUpdate.STATUS
        ]
        assert [u.type for u in seen] == [
            TradeUpdate.FILL,
            TradeUpdate.FILL,
            TradeUpdate.CORRECTED,
            TradeUpdate.BUSTED,
        ]
        corrected, busted = seen[2], seen[3]
        assert (
            corrected.exec_id == 'E1' and corrected.fill and corrected.fill.price == 149
        )
        assert busted.exec_id == 'E2'
        assert [f.exec_id for f in trade.fills] == ['E3']


def test_connect_says_what_is_missing(ib: _ibkit.FakeFix) -> None:
    with pytest.raises(ibkit.errors.InvalidArgumentError, match='no account'):
        fix.connect('127.0.0.1', ib.port, sender_comp_id='CLIENT', account='')
    with pytest.raises(ibkit.errors.InvalidArgumentError, match='SenderCompID'):
        fix.connect('127.0.0.1', ib.port, sender_comp_id='', account='U1')
    with pytest.raises(ibkit.errors.InvalidArgumentError, match='ca_file'):
        fix.connect(
            '127.0.0.1',
            ib.port,
            sender_comp_id='CLIENT',
            account='U1',
            tls=fix.Tls('/no/such/file.pem'),
        )
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0))
        free: int = s.getsockname()[1]
    with pytest.raises(ibkit.errors.ConnectionError, match='could not open'):
        fix.connect('127.0.0.1', free, sender_comp_id='CLIENT', account='U1')

    silent = socket.create_server(('127.0.0.1', 0))
    port: int = silent.getsockname()[1]
    threading.Thread(target=lambda: silent.accept(), daemon=True).start()
    with pytest.raises(fix.LogonError):
        fix.connect(
            '127.0.0.1', port, sender_comp_id='CLIENT', account='U1', timeout=0.5
        )
    silent.close()


def test_options_reach_the_logon(ib: _ibkit.FakeFix, tmp_path: object) -> None:
    store = f'{tmp_path}/fix.seq'
    with fix.connect(
        '127.0.0.1',
        ib.port,
        sender_comp_id='CLIENT',
        account='U1',
        sender_sub_id='DESK',
        on_behalf_of=fix.OnBehalfOf('BUREAU', 'C1'),
        store=store,
        heartbeat=10,
        reset_on_logon=True,
        compression=False,
        reconnect=0.2,
    ) as client:
        client.orders.place(AAPL, Order.market('buy', 1))
        _, d, _ = next_message(ib)
        assert (d[50], d[115], d[116]) == ('DESK', 'BUREAU', 'C1')
        ib.drop_connection()
        # A place on the dropped link would never reach IB (the logon resets
        # the sequence numbers): wait until the session is back.
        for connected in (False, True):
            for _ in range(200):
                if client.is_connected == connected:
                    break
                time.sleep(0.02)
            assert client.is_connected == connected
        client.orders.place(AAPL, Order.market('buy', 2))
        assert next_message(ib)[1][38] == '2'


# ---- order types and features ----------------------------------------------------


def placed(
    ib: _ibkit.FakeFix, client: fix.Client, order: Order, extras: Extras | None = None
) -> Fields:
    if extras is None:
        client.orders.place(AAPL, order)
    else:
        client.orders.place_with(AAPL, order, extras)
    return next_message(ib)[2]


def has(fields: Fields, expected: list[str]) -> None:
    pairs = [f'{t}={v}' for t, v in fields]
    missing = [e for e in expected if e not in pairs]
    assert not missing, f'{missing} not in {pairs}'


def test_order_types_lower_to_ibs_tags(ib: _ibkit.FakeFix) -> None:
    with connect(ib) as client:
        has(
            placed(ib, client, Order.midpoint_peg('buy', 100, 150)),
            ['40=P', '18=M', '211=0', '44=150'],
        )
        has(
            placed(ib, client, Order.relative('sell', 100, 0.05, 80)),
            ['40=P', '18=R', '211=0.05', '44=80'],
        )
        has(
            placed(ib, client, Order.passive_relative('sell', 100, 0.5, 80)),
            ['40=PSVR', '211=0.5'],
        )
        has(
            placed(ib, client, Order.trailing_stop('sell', 100, Trail(percent=5))),
            ['40=P', '18=a', '211=5', '6268=100'],
        )
        has(
            placed(
                ib,
                client,
                Order.trailing_stop_limit('sell', 100, 15.1, Trail(amount=0.5), -0.1),
            ),
            ['40=TSL', '44=15.1', '211=0.5', '6370=-0.1'],
        )
        has(
            placed(ib, client, Order.snap_to_midpoint('buy', 100, 0.02)),
            ['40=SMID', '211=0.02'],
        )
        has(
            placed(ib, client, Order.snap_to_market('buy', 100, 0.02)),
            ['40=SMKT', '211=0.02'],
        )
        has(
            placed(ib, client, Order.market_if_touched('buy', 100, 149)),
            ['40=J', '99=149'],
        )
        has(
            placed(ib, client, Order.limit_if_touched('buy', 100, 149, 150)),
            ['40=LT', '99=149', '44=150'],
        )
        has(
            placed(ib, client, Order.limit_on_close('buy', 100, 150)),
            ['40=B', '44=150'],
        )
        has(placed(ib, client, Order.market_on_close('buy', 100)), ['40=5'])
        has(
            placed(ib, client, Order.market_peg('buy', 100, 0.01)),
            ['40=P', '18=P', '211=0.01'],
        )
        has(placed(ib, client, Order.midprice('buy', 100, 151)), ['40=MIDPX', '44=151'])
        has(placed(ib, client, Order.stop('sell', 100, 140)), ['40=3', '99=140'])
        has(
            placed(ib, client, Order.stop_limit('sell', 100, 139, 140)),
            ['40=4', '44=139', '99=140'],
        )
        best = PegBest(
            min_compete_size=200,
            compete_against_best_offset='upToMid',
            even_mid_offset=0.01,
            odd_mid_offset=0.005,
        )
        has(
            placed(ib, client, Order.peg_to_best('buy', 100, 150, best)),
            ['40=E2M', '8411=200', '8412=UpToMid', '8403=0.01', '8404=0.005'],
        )
        assert (
            Order.peg_to_best('buy', 1, 1, best).compete_against_best_offset
            == 'upToMid'
        )
        benchmark = PegToBenchmark(
            150, 400, range=(390, 410), change=PegChange(1, 2, decrease=True)
        )
        has(
            placed(ib, client, Order.peg_to_benchmark('buy', 100, benchmark)),
            [
                '40=PB',
                '99=150',
                '6580=400',
                '6152=390',
                '6153=410',
                '6938=-1',
                '6939=2',
            ],
        )
        peg = fix.PegToStock(2.5, 150, 50, range=(140, 160))
        has(
            placed(ib, client, Order.peg_to_stock('buy', 1, peg)),
            ['40=P', '18=s', '6151=150', '6152=140', '6153=160', '6154=50', '99=2.5'],
        )
        vol = Volatility(
            35,
            VolatilityPeriod.ANNUAL,
            VolatilityReference.BID_OR_ASK,
            continuous_update=True,
            hedge=Hedge.MARKET,
        )
        order = Order.volatility('sell', 10, vol)
        assert order.volatility_percent == 35
        has(
            placed(ib, client, order),
            ['9816=35', '6280=2', '6275=2', '6279=2', '6290=1'],
        )


def test_order_features_lower_to_ibs_tags(ib: _ibkit.FakeFix) -> None:
    limit = Order.limit('buy', 100, 150)
    with connect(ib) as client:
        window = AlgoWindow(start='20261123-14:30:00', allow_past_end=True)
        pct = limit.algo(Algo.percent_of_volume(0.1, window=window, no_take_liq=True))
        has(
            placed(ib, client, dataclasses.replace(pct, outside_rth=False)),
            [
                '18=e',
                '847=PctVol',
                '8706=0.1',
                '8708=20261123-14:30:00',
                '8700=1',
                '8704=1',
            ],
        )
        has(
            placed(ib, client, limit.algo(Algo.adaptive(fix.AdaptivePriority.PATIENT))),
            ['847=Adaptive', '8719=Patient'],
        )
        has(
            placed(
                ib,
                client,
                limit.algo(
                    Algo.arrival_px(0.2, RiskAversion.GET_DONE, force_completion=True)
                ),
            ),
            ['847=ArrivalPx', '849=0.2', '8707=GetDon', '8703=1'],
        )
        for algo in [
            Algo.vwap(),
            Algo.twap(),
            Algo.dark_ice(100),
            Algo.accumulate_distribute(100),
            Algo.close_px(0.1, RiskAversion.NEUTRAL),
            Algo.min_impact(0.1),
            Algo.balance_impact_risk(0.1, RiskAversion.PASSIVE),
        ]:
            name = {'accumulateDistribute': 'AD'}.get(
                algo.type.value, algo.type.value[0].upper() + algo.type.value[1:]
            )
            has(placed(ib, client, limit.algo(algo)), [f'847={name}'])
        has(
            placed(ib, client, limit.oca('g1', OcaType.REDUCE_WITH_BLOCK)),
            ['583=IBOCAGROUP g1', '6209=ReduceOnFillWBlock'],
        )
        has(
            placed(
                ib,
                client,
                Order.market('sell', 100).short_sale(ShortSale.other_broker('ABCD')),
            ),
            ['54=5', '6086=2', '114=N', '5700=ABCD'],
        )
        has(
            placed(
                ib,
                client,
                Order.market('sell', 100).short_sale(
                    ShortSale.exempt(ExemptReason.DOMESTIC_ARBITRAGE)
                ),
            ),
            ['54=6', '1688=5'],
        )
        mifir = Mifir(decision=Decider(algo='A1'), execution=Decider(person='P1'))
        has(placed(ib, client, limit.mifir(mifir)), ['8243=A1', '8254=P1'])
        has(
            placed(
                ib,
                client,
                limit.auction(AuctionStrategy.IMPROVE).trigger(
                    TriggerMethod.LAST_OR_BID_ASK
                ),
            ),
            ['6173=2', '6115=7'],
        )
        has(placed(ib, client, limit.ats_reroute(30)), ['8405=30', '6287=1'])
        stop = AdjustableStop(145, AdjustedStopLimit(143, 142.5))
        has(
            placed(ib, client, Order.stop('sell', 100, 140).adjustable_stop(stop)),
            ['6257=1', '6258=145', '6259=143', '6261=4', '6262=142.5'],
        )
        conditioned = limit.conditions(
            [PriceCondition(265598, 'SMART', 151)], ConditionAction.CANCEL
        )
        assert (
            conditioned.conditions_cancel_order
            and len(conditioned.order_conditions) == 1
        )
        has(placed(ib, client, conditioned), ['6136=1', '6123=265598'])
        has(placed(ib, client, limit.pair_trade(1.5)), ['6665=3', '6666=1.5'])
        details = dataclasses.replace(
            limit,
            hidden=True,
            min_qty=10,
            order_ref='r1',
            tif='GTC',
            allow_pre_open=True,
            not_held=True,
            sweep_to_fill=True,
        )
        has(
            placed(ib, client, details),
            ['111=0', '110=10', '6010=r1', '59=1', '6524=1', '6287=1', '6102=1'],
        )
        with pytest.raises(
            ibkit.errors.InvalidArgumentError, match='sender location id'
        ):
            es = Contract(
                symbol='ES',
                sec_type='FUT',
                last_trade_date_or_contract_month='202612',
                exchange='CME',
                currency='USD',
            )
            client.orders.place(es, limit.cme(False, 'OP1'))


def test_extras_and_combo_legs_carry_ibs_tags(ib: _ibkit.FakeFix) -> None:
    extras = Extras(
        parent='P1',
        capacity=Capacity.FIRM,
        smart_strategy=SmartStrategy.HIGHEST_REBATE,
        hkidr=Hkidr(1234, 'AB1'),
        close_odd_lot=True,
        dividend_schedule=(('20270101', 0.5), ('20270401', 0.6)),
        allocations=(('U2', 60), ('U3', 40)),
        fx_conversion=True,
        no_dark_pools=True,
        symbol_suffix='B',
    )
    with connect(ib) as client:
        has(
            placed(ib, client, Order.limit('buy', 100, 150), extras),
            ['6107=P1', '6122=f', '6559=1', '8429=1234', '8431=AB1', '8229=CLOSEODD',
             '6458=20270101/0.5,20270401/0.6', '78=2', '79=U2', '80=60', '6707=1', '6595=1', '65=B'],
        )  # fmt: skip
        stock = Contract(
            symbol='AAPL',
            sec_type='STK',
            exchange='SMART',
            currency='USD',
            primary_exchange='NASDAQ',
        )
        legs = [
            Leg(option(200), fix.Side.BUY, 1),
            Leg(
                stock,
                fix.Side.SELL,
                100,
                short_sale=ShortSale.other_broker('ABCD'),
                clearing_firm='CF1',
            ),
        ]
        combo = Contract(
            symbol='AAPL', sec_type='BAG', exchange='SMART', currency='USD'
        )
        client.orders.place_combo(
            combo, legs, Order.limit('buy', 1, 1.5).non_guaranteed()
        )
        has(
            next_message(ib)[2],
            ['624=5', '6215=N', '6216=ABCD', '6680=CF1', '6086=2', '6248=1'],
        )


def test_plain_order_fields_extras_and_cross_legs_carry_ibs_tags(
    ib: _ibkit.FakeFix,
) -> None:
    order = dataclasses.replace(
        Order.limit('buy', 100, 150),
        cash_qty=1000,
        display_size=10,
        discretionary_amt=0.1,
        rule80_a='A',
        origin=1,
        open_close='C',
        settling_firm='SF',
        clearing_account='CA',
        customer_account='CU',
        professional_customer=True,
        imbalance_only=True,
        include_overnight=True,
        min_trade_qty=5,
        use_price_mgmt_algo=True,
        tif='GTD',
        good_till_date='20261231-20:00:00',
        good_after_time='20261201-14:30:00',
    )
    extras = Extras(
        facilitation=fix.Facilitation(
            'X1', 'O', Capacity.FIRM, percentage=20, solicitation=True
        ),
        disable_fa_close_first=True,
        strict_per_account_allocation=True,
        delta_hedge=True,
        use_net_price=True,
        staged=True,
        deactivate_on_close=True,
        interest_schedule=(('20270101', 0.04),),
        volatility_cap_percent=5,
        volatility_cap_ticks=3,
        sender_location_id='US,NY',
    )
    with connect(ib) as client:
        has(
            placed(ib, client, order),
            ['152=1000', '111=10', '389=0.1', '47=A', '204=1', '77=C', '439=SF',
             '440=CA', '6207=CU', '6636=1', '6737=1', '8534=1', '8415=5', '8339=1',
             '59=6', '126=20261231-20:00:00', '168=20261201-14:30:00'],
        )  # fmt: skip
        has(
            placed(ib, client, Order.limit('buy', 100, 150), extras),
            ['142=US,NY', '6806=1', '6240=1', '6460=1', '6882=1', '6406=1', '6436=1',
             '6459=20270101/0.04', '6467=5', '6468=3', '6281=X1', '6284=O', '6285=f',
             '6286=20', '6390=SOLIC'],
        )  # fmt: skip
        legs = [
            Leg(option(200), fix.Side.BUY, 1, cross=('O', fix.Side.SELL)),
            Leg(option(210), fix.Side.SELL, 1, open_close='C'),
        ]
        combo = Contract(
            symbol='AAPL', sec_type='BAG', exchange='SMART', currency='USD'
        )
        client.orders.place_combo(combo, legs, Order.limit('buy', 1, 1))
        has(next_message(ib)[2], ['6396=O', '6401=2', '564=C'])
        trade = client.orders.place(AAPL, Order.market('buy', 1))
        with pytest.raises(ibkit.errors.InvalidArgumentError, match='no changes'):
            trade.modify()


def test_every_builder_keeps_what_it_sets() -> None:
    """The order fields that a FIX builder sets survive the Python order."""
    known = {key for _, key, _, _ in _layout(Order)}
    default: dict[str, object] = _ibkit.fix_order('market', None, ['buy', 1])
    side = ['buy', 100]
    vol = Volatility(
        35,
        VolatilityPeriod.DAILY,
        VolatilityReference.MIDPOINT,
        hedge=Hedge.LIMIT,
        underlying_range=(1, 2),
    )
    window = AlgoWindow(start='a', end='b', allow_past_end=True)
    built: list[tuple[str, list[object], object]] = [
        ('limit', [*side, 150], None),
        ('stop', [*side, 140], None),
        ('stop_limit', [*side, 139, 140], None),
        ('market_on_close', side, None),
        ('limit_on_close', [*side, 150], None),
        ('market_if_touched', [*side, 149], None),
        ('limit_if_touched', [*side, 149, 150], None),
        ('relative', [*side, 0.05, 150], None),
        ('market_peg', [*side, 0.05], None),
        ('midpoint_peg', [*side, 150], None),
        ('passive_relative', [*side, 0.05, 150], None),
        ('peg_to_best', [*side, 150, PegBest(1, 'upToMid', 0.01, 0.02)], None),
        ('peg_to_stock', [*side, fix.PegToStock(1, 2, 3, range=(1, 2))], None),
        (
            'peg_to_benchmark',
            [*side, PegToBenchmark(1, 2, range=(1, 2), change=PegChange(1, 2, True))],
            None,
        ),
        ('trailing_stop', [*side, Trail(percent=1)], None),
        ('trailing_stop_limit', [*side, 150, Trail(amount=1), 0.1], None),
        ('snap_to_market', [*side, 0.1], None),
        ('snap_to_midpoint', [*side, 0.1], None),
        ('midprice', [*side, 151], None),
        ('volatility', [*side, vol], None),
        (
            'algo',
            [
                Algo.accumulate_distribute(
                    1,
                    time_between_orders=2,
                    randomize_time=True,
                    randomize_size=True,
                    catch_up=True,
                    wait_for_fill=True,
                    window=window,
                )
            ],
            {},
        ),
        (
            'algo',
            [
                Algo.close_px(
                    0.1, RiskAversion.AGGRESSIVE, start='s', force_completion=True
                )
            ],
            {},
        ),
        ('oca', ['g', OcaType.CANCEL_WITH_BLOCK], {}),
        (
            'adjustable_stop',
            [AdjustableStop(1, fix.AdjustedTrailLimit(2, 3, Trail(amount=1)))],
            {},
        ),
        (
            'conditions',
            [[PriceCondition(1, 'SMART', 2)], ConditionAction.CANCEL, True],
            {},
        ),
        ('cme', [True, 'op'], {}),
        ('mifir', [Mifir(Decider(person='p'), Decider(algo='a'))], {}),
        ('short_sale', [ShortSale.exempt(ExemptReason.VWAP)], {}),
        ('short_sale', [ShortSale.clearing_broker()], {}),
        ('short_sale', [ShortSale.ib_locates()], {}),
        ('auction', [AuctionStrategy.TRANSPARENT], {}),
        ('pair_trade', [2], {}),
        ('trigger', [TriggerMethod.DOUBLE_LAST], {}),
        ('ats_reroute', [10], {}),
        ('non_guaranteed', [], {}),
    ]
    for method, args, base in built:
        out: dict[str, object] = _ibkit.fix_order(method, base, [wire(a) for a in args])
        changed = {k for k, v in out.items() if v != default[k]} - {
            'action',
            'orderType',
        }
        assert changed, method
        assert changed <= known, f'{method} sets {changed - known}, which Order drops'
        # The Python order gives Rust the same order back.
        again: dict[str, object] = _ibkit.fix_order(
            'non_guaranteed', wire(from_wire(Order, out)), []
        )
        assert again == _ibkit.fix_order('non_guaranteed', out, []), method


# ---- asyncio ---------------------------------------------------------------------


async def test_async_client(ib: _ibkit.FakeFix) -> None:
    async def fake() -> tuple[str, dict[int, str], Fields]:
        return await asyncio.to_thread(next_message, ib)

    async with fix.connect_async(
        '127.0.0.1', ib.port, sender_comp_id='CLIENT', account='U1', request_timeout=5
    ) as client:
        assert isinstance(client, fix.AsyncClient) and client.is_connected
        trade = client.orders.place(AAPL, Order.limit('buy', 100, 150))
        _, d, _ = await fake()
        ib.send('8', report(d[11], '0', '0', 0, 100))

        modify = asyncio.ensure_future(trade.modify(lmt_price=151))
        _, g, _ = await fake()
        ib.send('8', setting(report(g[11], '5', '5', 0, 100), {41: d[11]}))
        await asyncio.wait_for(modify, 5)

        for call in (trade.pause, trade.resume):
            task = asyncio.ensure_future(call())
            _, p, _ = await fake()
            ib.send('8', report(p[11], '0', '0', 0, 100))
            await asyncio.wait_for(task, 5)

        status = asyncio.ensure_future(client.orders.status())
        await fake()
        ib.send('8', setting(report('*', '0', '0', 0, 0), {20: 3}))
        assert await asyncio.wait_for(status, 5) == []

        refresh = asyncio.ensure_future(trade.refresh())
        _, h, _ = await fake()
        ib.send('8', setting(report(h[11], '0', '0', 0, 100), {20: 3}))
        assert await asyncio.wait_for(refresh, 5) is TradeStatus.SUBMITTED

        preview = asyncio.ensure_future(
            client.orders.preview(AAPL, Order.market('buy', 1))
        )
        _, w, _ = await fake()
        ib.send('8', setting(report(w[11], 'A', 'A', 0, 1), {20: 3, 6092: 10}))
        assert (await asyncio.wait_for(preview, 5)).init_margin == 10

        allocation = Allocation(AAPL, 'BUY', 100, 150, '20261123', (('BRK1', 100),))
        for send in (
            lambda: client.allocations.send(allocation),
            lambda: client.allocations.replace('A1', allocation),
            lambda: client.allocations.cancel('A1', allocation),
        ):
            task = asyncio.ensure_future(send())
            _, j, _ = await fake()
            ib.send('P', ack(j[70], 3))
            assert (await asyncio.wait_for(task, 5)).status is AllocStatus.RECEIVED

        reports = client.reports()
        cancel = asyncio.ensure_future(trade.cancel())
        _, f, _ = await fake()
        ib.send('8', report(f[11], '4', '4', 0, 0))
        await asyncio.wait_for(cancel, 5)
        assert await trade.wait(timeout=5) is TradeStatus.CANCELLED
        async with reports:
            async for r in reports:
                assert r.ord_status == '4'
                break
        updates = [u.type async for u in trade.updates()]
        assert updates[0] is TradeUpdate.STATUS and updates[-1] is TradeUpdate.STATUS

        bulletins = client.bulletins()
        ib.send('B', [(61, '2'), (148, 'Note'), (6143, '1'), (207, 'ALL')])
        async for b in bulletins:
            assert b.urgency is Urgency.BACKGROUND
            break
        messages = client.messages()
        ib.send('B', [(61, '0'), (148, 'Again'), (6143, '2'), (207, 'ALL')])
        async for m in messages:
            assert m.msg_type == 'B'
            break
        acks = client.allocations.acks()
        acks.close()
        assert [a async for a in acks] == []
        client.send('H', [(11, '*'), (1, 'U1')])
        assert (await fake())[0] == 'H'
        combo = Contract(
            symbol='AAPL', sec_type='BAG', exchange='SMART', currency='USD'
        )
        client.orders.place_combo(
            combo,
            [Leg(option(200), fix.Side.BUY, 1), Leg(option(210), fix.Side.SELL, 1)],
            Order.limit('buy', 1, 1),
        )
        assert (await fake())[0] == 'AB'
        client.orders.place_with(AAPL, Order.market('buy', 1), Extras(staged=True))
        assert (await fake())[1][6406] == '1'
        client.orders.exercise(option(200), Order.market('buy', 1), ExerciseType.LAPSE)
        assert (await fake())[1][6809] == '2'
        assert [t.cl_ord_id for t in client.orders.open()] != []


# ---- parity ----------------------------------------------------------------------

PAIRS: list[tuple[type, type]] = [
    (fix.Client, fix.AsyncClient),
    (fix.Orders, fix.AsyncOrders),
    (fix.Trade, fix.AsyncTrade),
    (fix.Allocations, fix.AsyncAllocations),
    (fix.Feed, fix.AsyncFeed),
]
COROUTINES: dict[str, set[str]] = {
    'AsyncOrders': {'preview', 'status'},
    'AsyncTrade': {'wait', 'modify', 'pause', 'resume', 'cancel', 'refresh'},
    'AsyncAllocations': {'send', 'replace', 'cancel'},
}


def shapes(cls: type) -> dict[str, str]:
    out: dict[str, str] = {
        name: f'attribute: {hint}'
        for name, hint in inspect.get_annotations(cls).items()
    }
    for name, member in vars(cls).items():
        if name.startswith('_'):
            continue
        if isinstance(member, property):
            assert member.fget is not None
            out[name] = f'property: {inspect.signature(member.fget).return_annotation}'
        else:
            out[name] = f'method: {inspect.signature(member)}'
    return {name: shape.replace('Async', '') for name, shape in out.items()}


@pytest.mark.parametrize('sync, async_', PAIRS, ids=[s.__name__ for s, _ in PAIRS])
def test_sync_and_async_fix_classes_match(sync: type, async_: type) -> None:
    assert shapes(sync) == shapes(async_)
    coroutines = COROUTINES.get(async_.__name__, set())
    for name, member in vars(async_).items():
        if not name.startswith('_') and callable(member):
            assert inspect.iscoroutinefunction(member) == (name in coroutines), name
            assert not inspect.iscoroutinefunction(vars(sync)[name]), name


def test_fix_connect_and_connect_async_match() -> None:
    assert (
        inspect.signature(fix.connect).parameters
        == inspect.signature(fix.connect_async).parameters
    )


def test_blocking_fix_waits_stop_on_ctrl_c(ib: _ibkit.FakeFix) -> None:
    with connect(ib) as client:
        trade = client.orders.place(AAPL, Order.market('buy', 1))
        next_message(ib)
        reports = client.reports()
        waits: list[Callable[[], object]] = [trade.wait, lambda: list(reports)]
        for wait in waits:
            threading.Timer(0.3, _thread.interrupt_main).start()
            started = time.monotonic()
            with pytest.raises(KeyboardInterrupt):
                wait()
            assert time.monotonic() - started < 2


def test_fix_over_tls(tmp_path: Path) -> None:
    cert, key = tmp_path / 'cert.pem', tmp_path / 'key.pem'
    subprocess.run(
        ['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1',
         '-keyout', str(key), '-out', str(cert), '-subj', '/CN=localhost',
         '-addext', 'subjectAltName=DNS:localhost', '-addext', 'basicConstraints=critical,CA:FALSE',
         '-addext', 'extendedKeyUsage=serverAuth'],
        capture_output=True, check=True,
    )  # fmt: skip
    ib = _ibkit.FakeFix(tls=(str(cert), str(key)))
    tls = fix.Tls(str(cert), server_name='localhost')
    with fix.connect(
        '127.0.0.1',
        ib.port,
        sender_comp_id='CLIENT',
        account='U1',
        tls=tls,
        request_timeout=5,
    ) as client:
        assert client.is_connected
        client.orders.place(AAPL, Order.market('buy', 1))
        assert next_message(ib)[0] == 'D'
    ib.close()


def test_logon_fields_go_on_the_logon(ib: _ibkit.FakeFix) -> None:
    with fix.connect(
        '127.0.0.1', ib.port, sender_comp_id='CLIENT', account='U1',
        logon_fields=[(553, 'user'), (554, 'secret')], max_latency=None,
    ) as client:  # fmt: skip
        assert client.is_connected
