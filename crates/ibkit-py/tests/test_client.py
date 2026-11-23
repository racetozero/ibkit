"""The ibkit.connect API (sync and asyncio) against the fake TWS server."""

from __future__ import annotations

import _thread
import asyncio
import inspect
import threading
import time
import warnings
from collections.abc import Callable

import ibkit
import ibkit.errors
import pytest
from conftest import ACCOUNT, Fake, place_order, until
from ibkit import (
    AmbiguousContractError,
    AsyncClient,
    AsyncContracts,
    AsyncMarket,
    AsyncOrders,
    AsyncQuoteStream,
    AsyncTrade,
    Client,
    Contract,
    ContractNotFoundError,
    Contracts,
    FillUpdate,
    InvalidArgumentError,
    Market,
    MarketData,
    Order,
    OrderRejectedError,
    Orders,
    Quote,
    QuoteStream,
    RequestError,
    Side,
    StatusUpdate,
    Trade,
    TradeStatus,
    TradeUpdate,
    _ibkit,
)

CANCEL_MKT_DATA = '2'
PLACE_ORDER = '3'


def connect(fake: Fake) -> Client:
    return ibkit.connect('127.0.0.1', fake.server.port, request_timeout=5)


def send_fill(fake: Fake, order_id: int) -> None:
    """The messages of an order that is acknowledged, then fills 100 at 150.
    The execution id and perm id are new: the client matches fills by them."""
    new = {'e1': f'e{order_id}', '777': str(order_id * 10)}
    for message in place_order([PLACE_ORDER, str(order_id), '265598', 'AAPL']):
        fake.server.send([new.get(f, f) for f in message])


# ---- sync -----------------------------------------------------------------------


def test_connect_and_close(fake: Fake) -> None:
    with connect(fake) as ib:
        assert ib.is_connected
        assert ib.accounts == [ACCOUNT]
        assert ib.server_version == 178
    assert not ib.is_connected


def test_connect_refuses_a_negative_timeout(fake: Fake) -> None:
    with pytest.raises(InvalidArgumentError, match='timeout=-1'):
        ibkit.connect('127.0.0.1', fake.server.port, timeout=-1)


def test_resolve(fake: Fake) -> None:
    with connect(fake) as ib:
        aapl = ib.contracts.stock('AAPL')
        assert (aapl.con_id, aapl.exchange, aapl.primary_exchange) == (
            265598,
            'SMART',
            'NASDAQ',
        )
        assert ib.contracts.resolve(aapl) == aapl
        assert ib.contracts.details(aapl)[0].long_name == 'APPLE INC'

        with pytest.raises(ContractNotFoundError) as missing:
            ib.contracts.resolve(Contract.stock('XYZ'))
        assert isinstance(missing.value, LookupError)
        assert missing.value.contract == 'STK XYZ SMART USD'

        with pytest.raises(AmbiguousContractError) as ambiguous:
            ib.contracts.stock('AMB')
        candidates = ambiguous.value.candidates
        assert [c.con_id for c in candidates] == [265598, 265599]
        assert all(isinstance(c, Contract) for c in candidates)


def test_quote(fake: Fake) -> None:
    with connect(fake) as ib:
        q = ib.market.quote(Contract.stock('AAPL'))
        assert (q.bid, q.ask, q.last, q.volume) == (150.25, 150.5, 150.4, 12345)
        assert q.mid == 150.375
        assert (q.open, q.close) == (None, None)
        assert q.data is MarketData.LIVE
        with pytest.raises(RequestError) as refused:
            ib.market.quote(Contract.stock('NOPERM'))
        assert refused.value.code == 354


def test_stream(fake: Fake) -> None:
    with connect(fake) as ib:
        aapl = Contract.stock('AAPL')
        with ib.market.stream(aapl) as quotes:
            assert quotes.contract.symbol == 'AAPL'
            with pytest.raises(InvalidArgumentError, match='already open'):
                ib.market.stream(aapl)
            for q in quotes:
                assert (q.bid, q.ask) == (150.25, 150.5)
                assert quotes.latest.bid == 150.25
                break
            until(lambda: fake.count(CANCEL_MKT_DATA) == 1)  # break closed it
            assert list(quotes) == [], 'a closed stream ends'
        assert fake.count(CANCEL_MKT_DATA) == 1, 'a stream cancels once'
        with ib.market.stream(aapl):
            pass
        until(lambda: fake.count(CANCEL_MKT_DATA) == 2)  # leaving the block closed it

        with pytest.raises(RequestError) as refused:
            for _ in ib.market.stream(Contract.stock('NOPERM')):
                pass
        assert refused.value.code == 354


def test_place_and_wait_filled(fake: Fake) -> None:
    with connect(fake) as ib:
        trade = ib.orders.place(Contract.stock('AAPL'), Order.limit('buy', 100, 150))
        assert trade.wait(timeout=5) is TradeStatus.FILLED
        assert (trade.filled, trade.remaining, trade.avg_fill_price) == (100, 0, 150)
        [fill] = trade.fills
        assert (fill.execution.shares, fill.execution.side) == (100, Side.BUY)
        until(lambda: trade.fills[0].commission_report is not None)  # it comes last
        report = trade.fills[0].commission_report
        assert report is not None
        assert (report.commission, report.currency) == (1.0, 'USD')
        assert trade.order.limit_price == 150
        assert trade.order.side is Side.BUY


def test_place_rejected(fake: Fake) -> None:
    with connect(fake) as ib:
        trade = ib.orders.place(Contract.stock('REJ'), Order.limit('buy', 1, 1))
        with pytest.raises(OrderRejectedError) as rejected:
            trade.wait(timeout=5)
        assert (rejected.value.order_id, rejected.value.code) == (trade.order_id, 201)
        assert rejected.value.reason.endswith('Order rejected')
        assert str(rejected.value).startswith(f'TWS rejected order {trade.order_id}')


def test_cancel_and_wait_timeout(fake: Fake) -> None:
    with connect(fake) as ib:
        trade = ib.orders.place(Contract.stock('MSFT'), Order.limit('buy', 100, 150))
        until(lambda: trade.status is TradeStatus.SUBMITTED)
        assert [t.order_id for t in ib.orders.open()] == [trade.order_id]
        with pytest.raises(ibkit.errors.TimeoutError, match='not done after'):
            trade.wait(timeout=0.2)
        trade.cancel()
        assert trade.wait(timeout=5) is TradeStatus.CANCELLED
        assert ib.orders.open() == []


def test_modify(fake: Fake) -> None:
    with connect(fake) as ib:
        trade = ib.orders.place(Contract.stock('MSFT'), Order.limit('buy', 100, 150))
        trade.modify(limit_price=149.5)
        until(lambda: fake.count(PLACE_ORDER) == 2)
        first, second = [r for r in fake.requests if r[0] == PLACE_ORDER]
        assert first[1] == second[1] == str(trade.order_id)
        assert '149.5' in second
        with pytest.raises(InvalidArgumentError, match='no changes'):
            trade.modify()


def check_updates(seen: list[TradeUpdate]) -> None:
    assert seen[:2] == [
        StatusUpdate(TradeStatus.PENDING_SUBMIT),
        StatusUpdate(TradeStatus.SUBMITTED),
    ]
    assert isinstance(seen[2], FillUpdate) and seen[2].fill.execution.shares == 100
    assert seen[3:] == [StatusUpdate(TradeStatus.FILLED)]


def test_updates_in_order(fake: Fake) -> None:
    with connect(fake) as ib:
        live = ib.orders.place(Contract.stock('HOLD'), Order.market('buy', 100))
        updates = live.updates()
        send_fill(fake, live.order_id)
        check_updates(list(updates))

        # On a done order, updates() gives its history and ends.
        done = ib.orders.place(Contract.stock('AAPL'), Order.limit('buy', 100, 150))
        assert done.wait(timeout=5) is TradeStatus.FILLED
        check_updates(list(done.updates()))


def test_close_from_another_thread_ends_a_waiting_loop(fake: Fake) -> None:
    with connect(fake) as ib:
        hold = Contract.stock('HOLD')  # the fake sends no quotes for it
        quotes = ib.market.stream(hold)
        seen: list[Quote] = []
        reader = threading.Thread(target=lambda: seen.extend(quotes))
        reader.start()
        time.sleep(0.2)  # the reader now waits for a quote
        quotes.close()
        ib.market.stream(hold).close()  # the subscription is already gone
        reader.join(5)
        assert not reader.is_alive() and seen == []
        until(lambda: fake.count(CANCEL_MKT_DATA) == 2)


async def test_close_from_another_task_ends_a_waiting_loop(fake: Fake) -> None:
    ib = await ibkit.connect_async('127.0.0.1', fake.server.port, request_timeout=5)
    hold = Contract.stock('HOLD')
    quotes = ib.market.stream(hold)

    async def read() -> list[Quote]:
        return [q async for q in quotes]

    reader = asyncio.ensure_future(read())
    await asyncio.sleep(0.2)  # the reader now waits for a quote
    quotes.close()
    ib.market.stream(hold).close()  # the subscription is already gone
    assert await asyncio.wait_for(reader, 5) == []
    for _ in range(250):
        if fake.count(CANCEL_MKT_DATA) == 2:
            break
        await asyncio.sleep(0.02)
    assert fake.count(CANCEL_MKT_DATA) == 2
    await ib.close()


def test_blocking_waits_stop_on_ctrl_c(fake: Fake) -> None:
    with connect(fake) as ib:
        working = ib.orders.place(Contract.stock('MSFT'), Order.limit('buy', 100, 150))
        held = ib.market.stream(Contract.stock('HOLD'))
        waits: list[Callable[[], object]] = [working.wait, lambda: list(held)]
        for wait in waits:
            threading.Timer(0.3, _thread.interrupt_main).start()
            started = time.monotonic()
            with pytest.raises(KeyboardInterrupt):
                wait()
            assert time.monotonic() - started < 2
        # The interrupted loop closed its stream, so the contract streams again.
        until(lambda: fake.count(CANCEL_MKT_DATA) == 1)
        ib.market.stream(Contract.stock('HOLD')).close()


async def test_sync_client_blocks_in_an_event_loop_without_a_warning(
    fake: Fake,
) -> None:
    with warnings.catch_warnings():
        warnings.simplefilter('error')
        with connect(fake) as ib:
            assert ib.contracts.stock('AAPL').con_id == 265598


# ---- asyncio --------------------------------------------------------------------


async def test_async_connect_resolve_and_quote(fake: Fake) -> None:
    async with ibkit.connect_async(
        '127.0.0.1', fake.server.port, request_timeout=5
    ) as ib:
        assert isinstance(ib, AsyncClient)
        assert ib.accounts == [ACCOUNT]
        aapl = await ib.contracts.stock('AAPL')
        assert aapl.con_id == 265598
        with pytest.raises(ContractNotFoundError):
            await ib.contracts.resolve(Contract.stock('XYZ'))
        with pytest.raises(AmbiguousContractError) as ambiguous:
            await ib.contracts.stock('AMB')
        assert [c.con_id for c in ambiguous.value.candidates] == [265598, 265599]
        assert (await ib.market.quote(aapl)).mid == 150.375
        with pytest.raises(RequestError) as refused:
            await ib.market.quote(Contract.stock('NOPERM'))
        assert refused.value.code == 354
    assert not ib.is_connected


async def test_async_stream(fake: Fake) -> None:
    ib = await ibkit.connect_async('127.0.0.1', fake.server.port, request_timeout=5)
    aapl = Contract.stock('AAPL')
    quotes = ib.market.stream(aapl)
    with pytest.raises(InvalidArgumentError, match='already open'):
        ib.market.stream(aapl)
    async for q in quotes:
        assert q.bid == 150.25
        break
    for _ in range(250):  # leaving the loop closes the stream
        if fake.count(CANCEL_MKT_DATA) == 1:
            break
        await asyncio.sleep(0.02)
    assert fake.count(CANCEL_MKT_DATA) == 1
    async with ib.market.stream(aapl):
        pass
    for _ in range(250):  # leaving the block closes it too
        if fake.count(CANCEL_MKT_DATA) == 2:
            break
        await asyncio.sleep(0.02)
    assert fake.count(CANCEL_MKT_DATA) == 2

    with pytest.raises(RequestError) as refused:
        async for _ in ib.market.stream(Contract.stock('NOPERM')):
            pass
    assert refused.value.code == 354
    await ib.close()


async def test_async_orders(fake: Fake) -> None:
    async with ibkit.connect_async(
        '127.0.0.1', fake.server.port, request_timeout=5
    ) as ib:
        filled = ib.orders.place(Contract.stock('AAPL'), Order.limit('buy', 100, 150))
        assert await filled.wait(timeout=5) is TradeStatus.FILLED

        rejected = ib.orders.place(Contract.stock('REJ'), Order.limit('buy', 1, 1))
        with pytest.raises(OrderRejectedError) as info:
            await rejected.wait()
        assert info.value.code == 201

        working = ib.orders.place(Contract.stock('MSFT'), Order.limit('buy', 100, 150))
        with pytest.raises(ibkit.errors.TimeoutError):
            await working.wait(timeout=0.2)
        working.modify(quantity=50)
        working.cancel()
        assert await working.wait(timeout=5) is TradeStatus.CANCELLED
        modified = [r for r in fake.requests if r[0] == PLACE_ORDER][-1]
        assert modified[1] == str(working.order_id) and '50' in modified

        held = ib.orders.place(Contract.stock('HOLD'), Order.market('sell', 100))
        updates = held.updates()
        send_fill(fake, held.order_id)
        check_updates([u async for u in updates])
        check_updates([u async for u in filled.updates()])


# ---- data ----------------------------------------------------------------------


def test_contract_and_order_constructors() -> None:
    assert Contract.forex('eurusd') == Contract(
        symbol='EUR', sec_type='CASH', exchange='IDEALPRO', currency='USD'
    )
    with pytest.raises(InvalidArgumentError, match='six letters'):
        Contract.forex('EUR')
    option = Contract.option('AAPL', '20260619', 150, 'C')
    assert (option.sec_type, option.last_trade_date_or_contract_month) == (
        'OPT',
        '20260619',
    )
    future = Contract.future('ES', '202612', 'CME')
    assert (future.sec_type, future.exchange, future.currency) == ('FUT', 'CME', 'USD')
    assert Order.stop_limit('sell', 5, 99, 100).stop_price == 100
    assert Order.market('BUY', 1).side is Side.BUY
    with pytest.raises(InvalidArgumentError, match="'hold' is not a Side"):
        Order.market('hold', 1)  # pyright: ignore[reportArgumentType]


# ---- parity ----------------------------------------------------------------------

PAIRS: list[tuple[type, type]] = [
    (vars(ibkit)[name.removeprefix('Async')], vars(ibkit)[name])
    for name in ibkit.__all__
    if name.startswith('Async')
]
# The async methods that wait for TWS; the others return at once in both.
COROUTINES: dict[str, set[str]] = {
    'AsyncClient': {'server_time', 'user_info', 'config', 'update_config', 'close'},
    'AsyncContracts': {
        'resolve',
        'stock',
        'details',
        'search',
        'option_chains',
        'market_rule',
        'smart_components',
    },
    'AsyncMarket': {
        'quote',
        'quote_with',
        'depth_exchanges',
        'implied_volatility',
        'option_price',
    },
    'AsyncHistory': {'bars', 'schedule', 'ticks', 'earliest', 'histogram'},
    'AsyncOrders': {
        'all_open',
        'completed',
        'executions',
        'soft_dollar_tiers',
        'preview',
    },
    'AsyncTrade': {'wait'},
    'AsyncAccount': {
        'summary',
        'values',
        'model_values',
        'positions',
        'model_positions',
        'family_codes',
    },
    'AsyncAdvisor': {'read', 'replace'},
    'AsyncScanner': {'parameters', 'scan'},
    'AsyncNews': {'providers', 'article', 'headlines'},
    'AsyncWsh': {'meta', 'events'},
    'AsyncDisplayGroups': {'list'},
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


def test_every_async_class_has_a_twin() -> None:
    names = {async_.__name__ for _, async_ in PAIRS}
    assert set(COROUTINES) <= names
    assert len(PAIRS) == 26, sorted(names)


@pytest.mark.parametrize('sync, async_', PAIRS, ids=[s.__name__ for s, _ in PAIRS])
def test_sync_and_async_classes_match(sync: type, async_: type) -> None:
    assert shapes(sync) == shapes(async_)
    coroutines = COROUTINES.get(async_.__name__, set())
    for name, member in vars(async_).items():
        if not name.startswith('_') and callable(member):
            assert inspect.iscoroutinefunction(member) == (name in coroutines), name
            assert not inspect.iscoroutinefunction(vars(sync)[name]), name


def test_connect_and_connect_async_match() -> None:
    assert (
        inspect.signature(ibkit.connect).parameters
        == inspect.signature(ibkit.connect_async).parameters
    )
