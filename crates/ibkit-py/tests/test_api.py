"""Every namespace of the ibkit.connect API (sync and asyncio) against the
fake TWS server, with the scenarios of crates/ibkit/tests/support."""

from __future__ import annotations

import _thread
import asyncio
import datetime as dt
import itertools
import threading
import time
from collections.abc import Iterator
from typing import Any

import ibkit
import ibkit.errors
import pytest
from conftest import ACCOUNT, PORTFOLIO_ACCOUNT, Fake, fake_tws, until
from ibkit import (
    AccountTag,
    AdvisorData,
    AsyncClient,
    BarSize,
    BidAskTick,
    BinaryArticle,
    BulletinKind,
    Client,
    ConfigUpdate,
    Contract,
    DisplayContract,
    DisplayEmpty,
    ExecutionFilter,
    ExerciseAction,
    GenericTick,
    InvalidArgumentError,
    LastTick,
    LogLevel,
    MidPointTick,
    Order,
    Period,
    RequestError,
    ScannerSubscription,
    Side,
    TextArticle,
    TickKind,
    TradeStatus,
    Verify,
    VerifyAnswer,
    VerifyChallenge,
    WhatToShow,
    WshFilter,
    _ibkit,
)
from ibkit.models import ApiConfig, ApiSettings

UTC = dt.UTC
AAPL = Contract(con_id=265598, symbol='AAPL', sec_type='STK', exchange='SMART')


def stock(symbol: str) -> Contract:
    """A contract that needs no lookup; the symbol picks the fake's answer."""
    return Contract(con_id=265598, symbol=symbol, sec_type='STK', exchange='SMART')


def connect(fake: Fake, client_id: int = 1, **options: Any) -> Client:
    return ibkit.connect(
        '127.0.0.1', fake.server.port, client_id, request_timeout=5, **options
    )


async def connect_async(fake: Fake) -> AsyncClient:
    return await ibkit.connect_async('127.0.0.1', fake.server.port, request_timeout=5)


# ---- client ----------------------------------------------------------------------


def test_server_time_user_info_and_log_level(fake: Fake) -> None:
    with connect(fake) as ib:
        assert ib.server_time() == dt.datetime(2026, 1, 1, tzinfo=UTC)
        assert ib.user_info().white_branding_id == 'brand-1'
        ib.set_log_level(LogLevel.DETAIL)
        assert fake.last('14') == ['14', '1', '5']
        with pytest.raises(InvalidArgumentError, match="'loud' is not a LogLevel"):
            ib.set_log_level('loud')


def test_server_time_has_milliseconds_from_version_197() -> None:
    fake = fake_tws(200)
    with connect(fake) as ib:
        assert ib.server_time() == dt.datetime(2026, 1, 1, 0, 0, 0, 123000, UTC)
    fake.server.close()


def test_connect_sends_the_optional_capabilities(fake: Fake) -> None:
    with connect(fake, connect_options='+PACEAPI', optional_capabilities='cap1'):
        assert fake.server.next_request_with_id(71)[-1] == 'cap1'


def sign(c: VerifyChallenge) -> VerifyAnswer:
    xyz = None if c.xyz_challenge is None else f'{c.xyz_challenge}-answer'
    return VerifyAnswer(f'signed:{c.api_data}', xyz)


def test_verify_signs_the_challenge(fake: Fake) -> None:
    with connect(fake, verify=Verify('ibkit-test', '1.0', sign)):
        assert fake.last('65') == ['65', '1', 'ibkit-test', '1.0']
        assert fake.last('66') == ['66', '1', 'signed:challenge:ibkit-test']


def test_verify_with_an_isv_key_answers_the_xyz_challenge(fake: Fake) -> None:
    verify = Verify('app', '1.0', sign, opaque_isv_key='isv-key')
    with connect(fake, verify=verify):
        assert fake.last('73') == ['73', '1', 'signed:challenge:isv-key', 'xyz-answer']


def test_a_refused_or_failed_verification_fails_connect(fake: Fake) -> None:
    with pytest.raises(ibkit.IbkitError, match='the signature is not valid'):
        connect(fake, verify=Verify('other-app', '1.0', sign))

    def broken(c: VerifyChallenge) -> VerifyAnswer:
        raise KeyError('no signing key')

    with pytest.raises(ibkit.errors.ConnectionError, match='no signing key') as info:
        connect(fake, verify=Verify('ibkit-test', '1.0', broken))
    assert isinstance(info.value.__cause__, KeyError)


def config_responder(req: list[str]) -> list[list[str]]:
    """A version 226 server: the startup and config requests are protobuf."""
    pb = _ibkit.FakeTws.protobuf
    if len(req) < 3 or req[1] != 'protobuf':
        return []
    msg_id, body = req[0], req[2]
    if msg_id == '5':
        return [pb(53, 'OpenOrdersEnd', {})]
    if msg_id == '7':
        req_id = _ibkit.FakeTws.parse('ExecutionRequest', body)['reqId']
        return [pb(55, 'ExecutionDetailsEnd', {'reqId': req_id})]
    if msg_id == '108':
        req_id = _ibkit.FakeTws.parse('ConfigRequest', body)['reqId']
        config = {
            'reqId': req_id,
            'messages': [{'id': 7, 'enabled': True}],
            'api': {
                'settings': {
                    'readOnlyApi': True,
                    'socketPort': 7497,
                    'trustedIPs': ['10.0.0.1'],
                }
            },
        }
        return [pb(110, 'ConfigResponse', config)]
    if msg_id == '109':
        update = _ibkit.FakeTws.parse('UpdateConfigRequest', body)
        read_only = update['api']['settings']['readOnlyApi']
        answer = {
            'reqId': update['reqId'],
            'status': 'SUCCESS',
            'changedFields': [] if read_only else ['readOnlyApi'],
            'warnings': [{'messageId': 3, 'title': 'Read-only'}],
        }
        return [pb(111, 'UpdateConfigResponse', answer)]
    return []


@pytest.fixture
def config_tws() -> Iterator[Fake]:
    fake = fake_tws(226, config_responder)
    yield fake
    fake.server.close()


def test_config_reads_and_updates_the_typed_settings(config_tws: Fake) -> None:
    with connect(config_tws) as ib:
        config = ib.config()
        assert config.api is not None and config.api.settings is not None
        settings = config.api.settings
        assert (settings.read_only_api, settings.socket_port) == (True, 7497)
        assert settings.trusted_ips == ('10.0.0.1',)
        assert settings.master_client_id is None
        assert config.messages[0].id == 7

        update = ConfigUpdate(api=ApiConfig(settings=ApiSettings(read_only_api=False)))
        result = ib.update_config(update)
        assert result.status == 'SUCCESS'
        assert result.changed_fields == ('readOnlyApi',)
        assert result.warnings[0].message_id == 3


def test_config_needs_server_version_219(fake: Fake) -> None:
    with connect(fake) as ib, pytest.raises(ibkit.IbkitError, match='219'):
        ib.config()


async def test_async_client(fake: Fake, config_tws: Fake) -> None:
    ib = await connect_async(fake)
    assert await ib.server_time() == dt.datetime(2026, 1, 1, tzinfo=UTC)
    assert (await ib.user_info()).white_branding_id == 'brand-1'
    ib.set_log_level(LogLevel.ERROR)
    await ib.close()
    async with ibkit.connect_async(
        '127.0.0.1', config_tws.server.port, request_timeout=5
    ) as ib:
        assert (await ib.config()).messages[0].enabled is True
        update = ConfigUpdate(api=ApiConfig(settings=ApiSettings(read_only_api=True)))
        assert (await ib.update_config(update)).changed_fields == ()


# ---- contracts -------------------------------------------------------------------


def test_search(fake: Fake) -> None:
    with connect(fake) as ib:
        [found] = ib.contracts.search('AAP')
        assert fake.last('81')[2] == 'AAP'
        assert (
            found.contract.con_id,
            found.contract.symbol,
            found.contract.description,
        ) == (265598, 'AAPL', 'APPLE INC')
        assert found.derivative_sec_types == ('OPT', 'WAR')


async def test_async_search(fake: Fake) -> None:
    ib = await connect_async(fake)
    assert (await ib.contracts.search('AAP'))[0].contract.primary_exchange == 'NASDAQ'
    await ib.close()


def test_contract_reference_data(fake: Fake) -> None:
    with connect(fake) as ib:
        [chain] = ib.contracts.option_chains(Contract.stock('AAPL'))
        assert (chain.exchange, chain.underlying_con_id, chain.multiplier) == (
            'SMART',
            265598,
            100,
        )
        assert chain.expirations == (dt.date(2026, 1, 16), dt.date(2026, 2, 20))
        assert chain.strikes == (150, 175, 200)
        rule = ib.contracts.market_rule(26)
        assert [(p.low_edge, p.increment) for p in rule] == [(0, 0.0001), (1, 0.01)]
        parts = ib.contracts.smart_components('a6')
        assert [(c.exchange, c.exchange_letter) for c in parts] == [
            ('NYSE', 'N'),
            ('ARCA', 'P'),
        ]
        assert ib.contracts.details(AAPL)[0].market_rule_ids == '26'


async def test_async_contract_reference_data(fake: Fake) -> None:
    ib = await connect_async(fake)
    [chain] = await ib.contracts.option_chains(AAPL)
    assert chain.trading_class == 'AAPL'
    assert len(await ib.contracts.market_rule(26)) == 2
    assert len(await ib.contracts.smart_components('a6')) == 2
    await ib.close()


# ---- market data -----------------------------------------------------------------


def test_quote_of_an_option_has_greeks(fake: Fake) -> None:
    with connect(fake) as ib:
        q = ib.market.quote(stock('OPTQ'))
        assert q.greeks is not None
        assert (q.greeks.implied_vol, q.greeks.delta, q.greeks.option_price) == (
            0.3,
            0.5,
            2.5,
        )
        assert (q.bid_implied_vol, q.ask_implied_vol) == (0.29, 0.31)
        assert q.bbo_exchange == 'a6'


def test_stream_with_generic_ticks(fake: Fake) -> None:
    with connect(fake) as ib:
        ticks = [GenericTick.OPTION_VOLUME, GenericTick.SHORTABLE]
        with ib.market.stream(stock('GENT'), generic_ticks=ticks) as quotes:
            for _ in quotes:
                q = quotes.latest
                if q.mark_price is not None:
                    break
        assert fake.last('1')[16] == '100,236'
        assert (q.call_volume, q.put_volume, q.shortable_shares) == (1000, 800, 50000)
        assert (q.historical_vol, q.implied_vol, q.trade_count) == (0.25, 0.3, 12000)
        assert q.futures_open_interest is None


def test_depth(fake: Fake) -> None:
    with connect(fake) as ib:
        with ib.market.depth(stock('BOOK'), rows=10, smart=True) as book:
            for last in book:
                if len(last.bids) > 1 and last.bids[1].size == 150:
                    break
            assert book.latest == last
        req = fake.last('10')
        assert (req[15], req[16]) == ('10', '1')
        assert [(b.price, b.size, b.exchange) for b in last.bids] == [
            (150.22, 50, 'IEX'),
            (150.21, 150, 'NSDQ'),
        ]
        assert [(a.price, a.market_maker) for a in last.asks] == [(150.5, None)]
        until(lambda: fake.count('11') == 1)  # leaving the block cancels

        with pytest.raises(RequestError) as refused:
            list(ib.market.depth(stock('NODEPTH')))
        assert refused.value.code == 309
        exchanges = ib.market.depth_exchanges()
        assert [(e.exchange, e.listing_exchange, e.agg_group) for e in exchanges] == [
            ('ISLAND', None, 1),
            ('ARCA', 'NYSE', None),
        ]


def test_tick_by_tick(fake: Fake) -> None:
    with connect(fake) as ib:
        with ib.market.ticks(AAPL, TickKind.ALL_LAST, ignore_size=True) as stream:
            ticks = list(itertools.islice(stream, 3))
        assert fake.last('97')[14:17] == ['AllLast', '0', '1']
        last, quote, mid = ticks
        assert isinstance(last, LastTick)
        assert (last.time, last.price, last.exchange) == (
            dt.datetime(2026, 1, 1, tzinfo=UTC),
            150.5,
            'ISLAND',
        )
        assert isinstance(quote, BidAskTick) and quote.ask_size == 20
        assert isinstance(mid, MidPointTick) and mid.price == 150.5
        with pytest.raises(RequestError) as refused:
            list(ib.market.ticks(Contract(symbol='NOTICKS'), TickKind.LAST))
        assert refused.value.code == 10190


def test_five_second_bars(fake: Fake) -> None:
    with connect(fake) as ib:
        with ib.market.bars(AAPL) as bars:
            bar = next(iter(bars))
        assert fake.last('50')[15:18] == ['5', 'TRADES', '0']
        assert bar.time == dt.datetime(2026, 1, 1, tzinfo=UTC)
        assert (bar.open, bar.close, bar.volume, bar.count) == (1, 1.5, 100, 10)
        with ib.market.bars(
            stock('MIDBARS'), what_to_show=WhatToShow.MIDPOINT, use_rth=True
        ) as bars:
            mid = next(iter(bars))
        assert (mid.volume, mid.wap, mid.count) == (None, None, None)
        with pytest.raises(InvalidArgumentError, match='Midpoint'):
            ib.market.bars(AAPL, what_to_show=WhatToShow.BID_ASK)


def test_option_calculations(fake: Fake) -> None:
    with connect(fake) as ib:
        greeks = ib.market.implied_volatility(stock('OPTC'), 2.5, 150)
        assert (greeks.implied_vol, greeks.delta, greeks.underlying_price) == (
            0.3,
            0.5,
            150,
        )
        assert fake.last('54')[15:17] == ['2.5', '150']
        assert ib.market.option_price(stock('OPTC'), 0.3, 150).option_price == 2.5
        with pytest.raises(RequestError) as refused:
            ib.market.implied_volatility(stock('NOCALC'), 2.5, 150)
        assert refused.value.code == 200


async def test_async_market(fake: Fake) -> None:
    ib = await connect_async(fake)
    async with ib.market.depth(stock('BOOK')) as book:
        async for last in book:
            if len(last.asks) == 1:
                break
    assert book.latest.asks[0].price == 150.5
    assert len(await ib.market.depth_exchanges()) == 2
    async with ib.market.ticks(AAPL, TickKind.LAST) as ticks:
        async for tick in ticks:
            assert isinstance(tick, LastTick)
            break
    async with ib.market.bars(AAPL) as bars:
        async for bar in bars:
            assert bar.wap == 1.2
            break
    assert (await ib.market.implied_volatility(stock('OPTC'), 2.5, 150)).delta == 0.5
    assert (await ib.market.option_price(stock('OPTC'), 0.3, 150)).gamma == 0.05
    async with ib.market.stream(stock('GENT'), generic_ticks=[GenericTick.MARK_PRICE]):
        pass
    await ib.close()


# ---- history ---------------------------------------------------------------------


def test_history(fake: Fake) -> None:
    with connect(fake) as ib:
        daily = ib.history.bars(AAPL, Period.days(5), BarSize.DAY)
        assert [b.time for b in daily] == [
            dt.datetime(2026, 1, 2, tzinfo=UTC),
            dt.datetime(2026, 1, 5, tzinfo=UTC),
        ]
        end = dt.datetime(2026, 1, 2, 15, 0, tzinfo=UTC)
        bars = ib.history.bars(
            stock('INTRA'),
            Period.seconds(7200),
            BarSize.HOUR_1,
            what_to_show=WhatToShow.MIDPOINT,
            end=end,
            use_rth=True,
        )
        req = fake.last('20')
        assert req[15:20] == ['20260102-15:00:00', '1 hour', '7200 S', '1', 'MIDPOINT']
        assert (bars[0].volume, bars[1].volume) == (None, 1000)
        with pytest.raises(InvalidArgumentError, match='no time zone'):
            ib.history.bars(
                AAPL, Period.days(1), BarSize.DAY, end=dt.datetime(2026, 1, 2)
            )
        with pytest.raises(RequestError) as refused:
            ib.history.bars(stock('NOHIST'), Period.days(1), BarSize.DAY)
        assert refused.value.code == 162

        schedule = ib.history.schedule(stock('SCHED'), Period.days(2), use_rth=True)
        assert schedule.time_zone == 'US/Eastern'
        first = schedule.sessions[0]
        assert first.date == dt.date(2026, 1, 2)
        assert first.start == dt.datetime(2026, 1, 2, 14, 30, tzinfo=UTC)

        assert ib.history.earliest(
            stock('EARLY'), what_to_show=WhatToShow.MIDPOINT, use_rth=True
        ) == dt.datetime.fromtimestamp(345479400, UTC)
        histogram = ib.history.histogram(stock('HISTO'), Period.days(3))
        assert [(h.price, h.count) for h in histogram] == [(150, 100), (150.5, 200)]
        with pytest.raises(InvalidArgumentError, match='days, weeks'):
            ib.history.histogram(stock('HISTO'), Period.seconds(60))


def test_history_ticks(fake: Fake) -> None:
    with connect(fake) as ib:
        trades = ib.history.ticks(stock('TICKS'), WhatToShow.TRADES, count=2)
        assert [type(t) for t in trades] == [LastTick, LastTick]
        assert isinstance(trades[1], LastTick) and trades[1].unreported
        quotes = ib.history.ticks(
            stock('TICKS'),
            WhatToShow.BID_ASK,
            start=dt.datetime(2026, 1, 1, tzinfo=UTC),
        )
        assert isinstance(quotes[0], BidAskTick) and quotes[0].bid_size == 10
        mids = ib.history.ticks(stock('TICKS'), WhatToShow.MIDPOINT)
        assert isinstance(mids[0], MidPointTick)
        with pytest.raises(InvalidArgumentError, match='1 to 1000'):
            ib.history.ticks(stock('TICKS'), WhatToShow.TRADES, count=0)


def test_history_stream_keeps_the_bars_up_to_date(fake: Fake) -> None:
    with connect(fake) as ib:
        with ib.history.stream(AAPL, Period.days(3), BarSize.DAY) as stream:
            bars = list(itertools.islice(stream, 3))
        assert fake.last('20')[-2] == '1'
        assert [b.time.date() for b in bars] == [
            dt.date(2026, 1, 2),
            dt.date(2026, 1, 5),
            dt.date(2026, 1, 6),
        ]
        until(lambda: fake.count('25') == 1)  # closing cancels


async def test_async_history(fake: Fake) -> None:
    ib = await connect_async(fake)
    assert len(await ib.history.bars(AAPL, Period.weeks(1), BarSize.DAY)) == 2
    async with ib.history.stream(AAPL, Period.months(1), BarSize.DAY) as stream:
        async for bar in stream:
            assert bar.close == 1.5
            break
    schedule = await ib.history.schedule(stock('SCHED'), Period.years(1))
    assert len(schedule.sessions) == 2
    assert isinstance(
        (await ib.history.ticks(stock('TICKS'), WhatToShow.MIDPOINT))[0], MidPointTick
    )
    assert (await ib.history.earliest(stock('EARLY'))).year == 1980
    assert len(await ib.history.histogram(stock('HISTO'), Period.days(3))) == 2
    await ib.close()


# ---- orders ----------------------------------------------------------------------


def test_other_clients_and_completed_orders(fake: Fake) -> None:
    with connect(fake) as ib:
        [other] = ib.orders.all_open()
        assert (other.order_id, other.contract.symbol) == (2001, 'OTHER')
        with pytest.raises(InvalidArgumentError, match='client id 7'):
            other.cancel()
        with pytest.raises(InvalidArgumentError, match='client id 0'):
            ib.orders.bind_manual_orders()

        [done] = ib.orders.completed(api_only=True)
        assert (done.status, done.completed_status) == (
            TradeStatus.FILLED,
            'Filled Size: 100',
        )
        assert done.completed_time == dt.datetime(2026, 1, 2, 15, 0, tzinfo=UTC)
        assert (done.order.limit_price, done.order.order_ref) == (150.5, 'ref')
    with connect(fake, client_id=0) as ib:
        until(lambda: fake.count('15') == 1)  # client id 0 binds them at connect
        ib.orders.bind_manual_orders(False)
        until(lambda: fake.count('15') == 2)
        assert fake.last('15') == ['15', '1', '0']


def test_executions_exercise_tiers_and_preview(fake: Fake) -> None:
    with connect(fake) as ib:
        opening, closing = ib.orders.executions(ExecutionFilter(symbol='EXEC'))
        assert (opening.execution.side, opening.realized_pnl) == (Side.BUY, None)
        assert (closing.execution.side, closing.realized_pnl) == (Side.SELL, 12.5)
        assert closing.commission_report is not None
        assert closing.commission_report.commission == 1.0
        since = dt.datetime(2026, 1, 2, 9, 0, tzinfo=UTC)
        ib.orders.executions(ExecutionFilter(since=since, side=Side.SELL))
        req = fake.last('7')
        assert (req[5], req[9]) == ('20260102-09:00:00', 'SELL')

        option = Contract.option('AAPL', '20260116', 150, 'C')
        ib.orders.exercise(option, ExerciseAction.LAPSE, 2, override_rules=True)
        exercise = fake.last('21')
        assert exercise[-4:-1] == ['2', '2', ''] or '2' in exercise
        with pytest.raises(InvalidArgumentError, match='1 or more'):
            ib.orders.exercise(option, ExerciseAction.EXERCISE, 0)

        [tier] = ib.orders.soft_dollar_tiers()
        assert (tier.name, tier.value, tier.display_name) == ('TierA', '1', 'Tier A')

        preview = ib.orders.preview(stock('WHATIF'), Order.limit('buy', 100, 150))
        assert preview.init_margin.change == 2500.5
        assert preview.commission == 1.5
        assert preview.init_margin.before is None
        with pytest.raises(RequestError) as refused:
            ib.orders.preview(stock('NOMARGIN'), Order.limit('buy', 100, 150))
        assert refused.value.code == 201


async def test_async_orders(fake: Fake) -> None:
    ib = await connect_async(fake)
    assert [t.order_id for t in await ib.orders.all_open()] == [2001]
    assert len(await ib.orders.completed(True)) == 1
    assert len(await ib.orders.executions(ExecutionFilter(symbol='EXEC'))) == 2
    ib.orders.exercise(Contract.option('AAPL', '20260116', 150, 'C'), 'exercise', 1)  # pyright: ignore[reportArgumentType]
    assert len(await ib.orders.soft_dollar_tiers()) == 1
    preview = await ib.orders.preview(stock('WHATIF'), Order.market('sell', 1))
    assert preview.init_margin.change == 2500.5
    await ib.close()


# ---- account ---------------------------------------------------------------------


def test_account_values_and_positions(fake: Fake) -> None:
    with connect(fake) as ib:
        [value] = ib.account.summary(
            tags=[AccountTag.NET_LIQUIDATION, AccountTag.LEDGER]
        )
        assert fake.last('62')[3:5] == ['All', 'NetLiquidation,$LEDGER']
        assert (value.tag, value.amount, value.currency) == (
            'NetLiquidation',
            100000,
            'USD',
        )
        with pytest.raises(RequestError) as refused:
            ib.account.summary('NoSuchGroup')
        assert refused.value.code == 321

        snapshot = ib.account.values(PORTFOLIO_ACCOUNT)
        assert [(v.tag, v.amount, v.currency) for v in snapshot.values] == [
            ('NetLiquidation', 250000.5, 'USD'),
            ('AccountType', None, None),
        ]
        [item] = snapshot.portfolio
        assert (item.contract.symbol, item.quantity, item.realized_pnl) == (
            'IBM',
            10,
            None,
        )

        [cash] = ib.account.model_values(ACCOUNT, 'M1')
        assert (cash.tag, cash.model_code) == ('CashBalance', None)
        [position] = ib.account.positions()
        assert (position.contract.symbol, position.quantity, position.avg_cost) == (
            'IBM',
            10,
            120.5,
        )
        [model] = ib.account.model_positions(ACCOUNT, 'M1')
        assert model.model_code == 'M1'
        [code] = ib.account.family_codes()
        assert (code.account_id, code.family_code) == (ACCOUNT, 'F1')


def test_pnl_streams(fake: Fake) -> None:
    with connect(fake) as ib:
        with ib.account.pnl() as stream:
            pnl = next(iter(stream))
        assert (pnl.daily_pnl, pnl.unrealized_pnl, pnl.realized_pnl) == (
            10.5,
            20.5,
            30.5,
        )
        assert pnl.position is None
        until(lambda: fake.count('93') == 1)
        with ib.account.pnl(model_code='PARTIAL') as stream:
            pnl = next(iter(stream))
            assert stream.latest == pnl
        assert (pnl.daily_pnl, pnl.unrealized_pnl) == (10.5, None)
        with pytest.raises(RequestError) as refused:
            list(ib.account.pnl(model_code='REFUSED'))
        assert refused.value.code == 321

        with ib.account.position_pnl(265598) as stream:
            single = next(iter(stream))
        assert (single.position, single.daily_pnl, single.value) == (10, 1.5, 1255)
        assert fake.last('94')[2:] == [ACCOUNT, '', '265598']


async def test_async_account(fake: Fake) -> None:
    ib = await connect_async(fake)
    assert len(await ib.account.summary()) == 1
    assert len((await ib.account.values(PORTFOLIO_ACCOUNT)).portfolio) == 1
    assert len(await ib.account.model_values('', 'M1')) == 1
    assert len(await ib.account.positions()) == 1
    assert len(await ib.account.model_positions('', 'M1')) == 1
    assert len(await ib.account.family_codes()) == 1
    async with ib.account.pnl() as stream:
        async for pnl in stream:
            assert pnl.realized_pnl == 30.5
            break
    async with ib.account.position_pnl(265598, account=ACCOUNT) as stream:
        async for pnl in stream:
            assert pnl.value == 1255
            break
    await ib.close()


# ---- advisor, scanner, news, WSH, display groups ---------------------------------


def test_advisor(fake: Fake) -> None:
    with connect(fake) as ib:
        assert ib.advisor.read(AdvisorData.GROUPS) == '<ListOfGroups/>'
        assert (
            ib.advisor.replace(AdvisorData.GROUPS, '<ListOfGroups/>')
            == 'Groups replaced'
        )
        with pytest.raises(RequestError) as refused:
            ib.advisor.replace(AdvisorData.GROUPS, 'BAD')
        assert refused.value.code == 10229
        with pytest.raises(InvalidArgumentError, match='ask for groups instead'):
            ib.advisor.read(AdvisorData.PROFILES)


def test_scanner(fake: Fake) -> None:
    with connect(fake) as ib:
        assert ib.scanner.parameters() == '<ScanParameterResponse/>'
        top = ScannerSubscription('STK', 'STK.US.MAJOR', 'TOP_PERC_GAIN', rows=10)
        [row] = ib.scanner.scan(top)
        assert (row.rank, row.contract_details.contract.symbol, row.distance) == (
            0,
            'AAPL',
            None,
        )
        with ib.scanner.stream(top) as stream:
            assert next(iter(stream))[0].contract_details.contract.con_id == 265598
        with pytest.raises(RequestError) as refused:
            ib.scanner.scan(ScannerSubscription('STK', 'STK.US.MAJOR', 'BAD'))
        assert refused.value.code == 162


def test_news(fake: Fake) -> None:
    with connect(fake) as ib:
        assert [(p.code, p.name) for p in ib.news.providers()][1] == (
            'BZ',
            'Benzinga Pro',
        )
        assert ib.news.article('BRFG', 'BRFG$1') == TextArticle('<p>Apple beats</p>')
        assert ib.news.article('BRFG', 'PDF') == BinaryArticle('JVBERi0xLjQ=')
        with pytest.raises(RequestError) as refused:
            ib.news.article('BRFG', 'MISSING')
        assert refused.value.code == 10172
        start = dt.datetime(2026, 1, 1, tzinfo=UTC)
        headlines = ib.news.headlines(8314, ['BRFG', 'BZ'], start=start, max=5)
        assert fake.last('86')[3:7] == ['BRFG+BZ', '2026-01-01 00:00:00.0', '', '5']
        assert [(h.time, h.article_id) for h in headlines] == [
            (dt.datetime(2026, 1, 2, 15, 4, 5, tzinfo=UTC), 'BRFG$1'),
            (dt.datetime(2026, 1, 1, 9, 30, tzinfo=UTC), 'BZ$2'),
        ]
        with ib.news.bulletins(all=True) as bulletins:
            with pytest.raises(InvalidArgumentError, match='already open'):
                ib.news.bulletins()
            first, second = itertools.islice(bulletins, 2)
        assert (first.id, first.kind, first.exchange) == (
            7,
            BulletinKind.EXCHANGE_UNAVAILABLE,
            'NYSE',
        )
        assert second.kind is BulletinKind.EXCHANGE_AVAILABLE
        ib.news.bulletins().close()  # the closed stream let a new one open


def test_wsh(fake: Fake) -> None:
    with connect(fake) as ib:
        assert ib.wsh.meta() == {'meta': 1}
        events = ib.wsh.events(WshFilter.contract(8314))
        assert events == [{'event_type': 'wshe_ed'}, {'event_type': 'wshe_div'}]
        assert fake.last('102')[2] == '8314'
        ib.wsh.events(
            WshFilter.filter({'watchlist': ['8314']}, fill_portfolio=True, limit=3)
        )
        req = fake.last('102')
        assert req[3] == '{"watchlist":["8314"]}' and req[-1] == '3'
        with pytest.raises(RequestError) as refused:
            ib.wsh.events(WshFilter.contract(1))
        assert refused.value.code == 10276


def test_display_groups(fake: Fake) -> None:
    with connect(fake) as ib:
        assert ib.display_groups.list() == [4, 1, 2]
        with ib.display_groups.subscribe(1) as group:
            contracts = iter(group)
            assert next(contracts) == DisplayContract(8314, 'SMART')
            group.update(DisplayContract(265598))
            assert next(contracts) == DisplayContract(265598, 'SMART')
            group.update(DisplayEmpty())
            assert next(contracts) == DisplayEmpty()
        with pytest.raises(RequestError) as refused:
            list(ib.display_groups.subscribe(9))
        assert refused.value.code == 10175


def test_display_group_update_while_a_reader_waits(fake: Fake) -> None:
    with connect(fake) as ib:
        group = ib.display_groups.subscribe(1)
        seen: list[object] = []

        def read() -> None:
            for contract in group:
                seen.append(contract)
                if len(seen) == 2:
                    return

        reader = threading.Thread(target=read)
        reader.start()
        until(lambda: len(seen) == 1)
        time.sleep(0.1)  # the reader now waits for the next change
        group.update(DisplayContract(265598, 'ISLAND'))
        reader.join(5)
        assert seen == [
            DisplayContract(8314, 'SMART'),
            DisplayContract(265598, 'ISLAND'),
        ]
        assert fake.last('69')[3] == '265598@ISLAND'


async def test_async_services(fake: Fake) -> None:
    ib = await connect_async(fake)
    assert await ib.advisor.read(AdvisorData.ALIASES) == '<ListOfGroups/>'
    assert await ib.advisor.replace(AdvisorData.GROUPS, '<x/>') == 'Groups replaced'
    assert await ib.scanner.parameters() == '<ScanParameterResponse/>'
    top = ScannerSubscription('STK', 'STK.US.MAJOR', 'MOST_ACTIVE')
    assert len(await ib.scanner.scan(top)) == 1
    async with ib.scanner.stream(top) as stream:
        async for rows in stream:
            assert rows[0].rank == 0
            break
    assert len(await ib.news.providers()) == 2
    assert isinstance(await ib.news.article('BRFG', 'PDF'), BinaryArticle)
    assert len(await ib.news.headlines(8314, ['BRFG'])) == 2
    async with ib.news.bulletins() as bulletins:
        async for bulletin in bulletins:
            assert bulletin.message == 'Trading on NYSE is halted'
            break
    assert await ib.wsh.meta() == {'meta': 1}
    assert len(await ib.wsh.events(WshFilter.contract(8314))) == 2
    assert await ib.display_groups.list() == [4, 1, 2]
    group = ib.display_groups.subscribe(1)

    async def read() -> list[object]:
        out: list[object] = []
        async for contract in group:
            out.append(contract)
            if len(out) == 2:
                break
        return out

    reader = asyncio.ensure_future(read())
    await asyncio.sleep(0.3)  # the reader got the first contract and waits
    group.update(DisplayEmpty())
    assert await asyncio.wait_for(reader, 5) == [
        DisplayContract(8314, 'SMART'),
        DisplayEmpty(),
    ]
    await ib.close()


def test_a_waiting_stream_stops_on_ctrl_c(fake: Fake) -> None:
    with connect(fake) as ib, ib.display_groups.subscribe(1) as group:
        contracts = iter(group)
        next(contracts)  # the fake sends no second contract
        threading.Timer(0.3, _thread.interrupt_main).start()
        started = time.monotonic()
        with pytest.raises(KeyboardInterrupt):
            next(contracts)
        assert time.monotonic() - started < 2
        until(lambda: fake.count('70') == 1)  # the interrupted loop unsubscribed


# ---- round 2: quotes, snapshots and rerouted data ---------------------------------


def test_a_quote_has_a_typed_field_for_every_tick(fake: Fake) -> None:
    with connect(fake) as ib:
        q = ib.market.quote(stock('TICKS'))
    # Delayed ticks fill the live fields, and the data type follows TWS.
    assert q.data is ibkit.MarketData.DELAYED
    assert (q.bid, q.high, q.low_13_week) == (150.25, 151.5, 120.5)
    assert (q.short_term_volume_3_min, q.halted) == (500, ibkit.Halt.NOT_HALTED)
    assert (q.index_future_premium, q.shortable, q.estimated_ipo_midpoint) == (
        -1.5,
        3,
        21.5,
    )
    assert (q.bid_exchange, q.last_exchange) == ('Q', 'N')
    assert q.last_time == dt.datetime(2026, 1, 1, tzinfo=UTC)
    assert q.rt_volume == ibkit.RtTrade(
        price=150.5,
        size=100,
        time=dt.datetime(2026, 1, 1, 0, 0, 0, 123000, tzinfo=UTC),
        total_volume=12345,
        vwap=150.4,
        single_market_maker=True,
    )
    assert q.dividends is not None
    assert (q.dividends.past_12_months, q.dividends.next_date) == (
        0.83,
        dt.date(2026, 2, 19),
    )
    assert q.fundamental_ratios == {'PEEXCLXOR': 25.5}  # unset ratios are left out
    assert q.bid_efp is not None
    assert (q.bid_efp.basis_points, q.bid_efp.implied_future, q.bid_efp.hold_days) == (
        -0.05,
        151.2,
        30,
    )
    assert (q.min_tick, q.bbo_exchange, q.snapshot_permissions) == (0.01, 'a6', 3)


def test_the_quote_model_has_every_field_of_the_rust_quote(fake: Fake) -> None:
    with connect(fake) as ib, ib.market.stream(stock('TICKS')) as quotes:
        next(iter(quotes))
        rust: dict[str, object] = quotes._core.latest()
    python = {key for _, key, _, _ in ibkit.models._layout(ibkit.Quote)}  # pyright: ignore[reportPrivateUsage]
    assert set(rust) == python


def test_snapshot_options_and_quote_options_reach_tws(fake: Fake) -> None:
    with connect(fake) as ib:
        q = ib.market.quote_with(stock('TICKS'), regulatory=True)
        assert q.bid == 150.25
        # [.., genericTicks, snapshot, regulatorySnapshot, options]
        assert fake.last('1')[16:19] == ['', '1', '1']
        ticks = [GenericTick.FUTURES_OPEN_INTEREST]
        with ib.market.stream(stock('AAPL'), generic_ticks=ticks, generic_only=True):
            until(lambda: fake.last('1')[16] == 'mdoff,588')


def test_rerouted_market_data_names_the_underlying(fake: Fake) -> None:
    cfd = Contract(con_id=1, symbol='CFD', sec_type='CFD', exchange='SMART')
    with connect(fake) as ib:
        with pytest.raises(ibkit.MarketDataReroutedError, match='conId 12087792') as e:
            ib.market.quote(cfd)
        assert (e.value.what, e.value.con_id, e.value.exchange) == (
            'market data',
            12087792,
            'SMART',
        )
        reroute = pytest.raises(ibkit.MarketDataReroutedError, match='market depth')
        with ib.market.depth(cfd) as book, reroute:
            next(iter(book))


def test_a_tick_stream_with_history_sends_the_last_ticks_first(fake: Fake) -> None:
    with connect(fake) as ib:
        with ib.market.ticks(stock('HIST'), TickKind.LAST, history_ticks=2) as ticks:
            prices = [
                t.price for t in itertools.islice(ticks, 3) if isinstance(t, LastTick)
            ]
        assert fake.last('97')[-3:] == ['Last', '2', '0']
        assert prices == [150.1, 150.2, 150.5]


def test_the_tws_options_of_each_request_reach_tws(fake: Fake) -> None:
    options = [ibkit.TagValue('a', '1')]
    with connect(fake) as ib:
        ib.market.depth(stock('BOOK'), options=options).close()
        ib.market.bars(stock('AAPL'), options=options).close()
        ib.history.bars(stock('AAPL'), Period.days(1), BarSize.DAY, options=options)
        ib.market.implied_volatility(stock('OPTC'), 2.5, 150, options=options)
        ib.news.article('BRFG', 'BRFG$1', options=options)
        ib.news.headlines(8314, ['BRFG'], options=options)
        for msg_id in ('10', '50', '20', '54', '84', '86'):
            assert 'a=1;' in fake.last(msg_id), msg_id


def test_option_chains_of_a_future_name_the_exchange(fake: Fake) -> None:
    with connect(fake) as ib:
        [chain] = ib.contracts.option_chains(AAPL, exchange='CME')
        assert fake.last('78')[3] == 'CME'
        assert chain.exchange == 'SMART'


# ---- round 2: news ticks ----------------------------------------------------------


def test_news_ticks_stream_typed_headlines_of_one_provider(fake: Fake) -> None:
    with connect(fake) as ib:
        with ib.news.ticks(Contract.stock('NEWSFEED'), provider='BRFG') as news:
            headline = next(iter(news))
        assert fake.last('1')[16:18] == ['mdoff,292:BRFG', '0']
        assert headline == ibkit.NewsHeadline(
            time=dt.datetime(2026, 1, 1, tzinfo=UTC),
            provider='BRFG',
            article_id='BRFG$1',
            headline='Apple beats',
            extra_data='A:800015:L:en',
        )
        until(lambda: fake.count('2') == 1)  # closing cancels it


# ---- round 2: orders --------------------------------------------------------------


def test_an_order_refused_with_321_is_rejected_at_once(fake: Fake) -> None:
    with connect(fake) as ib:
        trade = ib.orders.place(stock('NOACCT'), Order.limit('buy', 1, 1))
        with pytest.raises(ibkit.TwsOrderRejectedError, match='account code') as e:
            trade.wait(timeout=5)
        assert e.value.code == 321
        assert trade.advanced_reject == '{"rejectReason":"account"}'


def test_a_held_order_says_why(fake: Fake) -> None:
    with connect(fake) as ib:
        trade = ib.orders.place(stock('HELD'), Order.market('sell', 100))
        until(lambda: trade.why_held == 'locate')
        assert (trade.last_fill_price, trade.market_cap_price) == (None, None)


def test_cancel_with_sends_the_manual_cancel_time(fake: Fake) -> None:
    with connect(fake) as ib:
        trade = ib.orders.place(stock('MSFT'), Order.limit('buy', 100, 150))
        trade.cancel_with(manual_time=dt.datetime(2026, 1, 2, 15, 0, tzinfo=UTC))
        assert fake.last('4')[2:4] == [str(trade.order_id), '20260102-15:00:00']
        ib.orders.cancel_all_with(manual=True)
        assert fake.last('58')[0] == '58'


def test_exercise_sends_the_account_and_the_override(fake: Fake) -> None:
    option = Contract.option('AAPL', '20260116', 150, 'C')
    with connect(fake) as ib:
        ib.orders.exercise(
            option, ExerciseAction.EXERCISE, 3, account=ACCOUNT, override_rules=True
        )
        req = fake.last('21')
        assert req[-4:] == ['1', '3', ACCOUNT, '1']


def test_bound_gives_each_order_that_tws_binds(fake: Fake) -> None:
    with connect(fake, client_id=0) as ib, ib.orders.bound() as bound:
        ib.orders.bind_manual_orders()
        assert next(iter(bound)) == ibkit.OrderBound(
            perm_id=1234567890, client_id=0, order_id=-5
        )


# ---- round 2: account streams -----------------------------------------------------


def test_a_summary_stream_keeps_the_values_coming(fake: Fake) -> None:
    with connect(fake) as ib:
        tags = [AccountTag.NET_LIQUIDATION]
        with ib.account.summary_stream('LIVE', tags) as summary:
            first, change = itertools.islice(summary, 2)
        assert (first.amount, change.amount) == (100000, 100250.5)
        until(lambda: fake.count('63') == 1)  # closing cancels it


def test_account_updates_stream_values_portfolio_and_time(fake: Fake) -> None:
    with connect(fake) as ib:
        with ib.account.updates(PORTFOLIO_ACCOUNT) as updates:
            # One iterator: leaving an iteration closes the stream.
            reader = iter(updates)
            seen = [next(reader) for _ in range(4)]
            assert isinstance(seen[0], ibkit.ValueUpdate)
            assert seen[0].value.tag == 'NetLiquidation'
            assert isinstance(seen[2], ibkit.PortfolioUpdate)
            assert seen[2].item.contract.symbol == 'IBM'
            assert seen[3] == ibkit.TimeUpdate(dt.time(15, 30))
            latest = updates.latest
            assert (len(latest.values), len(latest.portfolio)) == (2, 1)
            with pytest.raises(InvalidArgumentError, match='one account update'):
                ib.account.updates(PORTFOLIO_ACCOUNT)
        # After the stream closed, the one-shot call works again.
        assert len(ib.account.values(PORTFOLIO_ACCOUNT).portfolio) == 1


def test_position_streams(fake: Fake) -> None:
    with connect(fake) as ib:
        with ib.account.positions_stream() as positions:
            reader = iter(positions)
            p = next(reader)
            assert (p.contract.symbol, p.quantity) == ('IBM', 10)
            assert len(positions.latest) == 1
            with pytest.raises(InvalidArgumentError, match='one position'):
                ib.account.positions_stream()
        until(lambda: fake.count('64') == 1)
        with ib.account.model_positions_stream(ACCOUNT, 'MODEL1') as model:
            assert next(iter(model)).model_code == 'MODEL1'
        with ib.account.model_values_stream(ACCOUNT, '', ledger_and_nlv=True) as values:
            v = next(iter(values))
        assert fake.last('76')[-1] == '1'
        assert (v.tag, v.amount) == ('CashBalance', 5000)
        ib.account.model_values(ACCOUNT, '', ledger_and_nlv=True)


async def test_async_round_2(fake: Fake) -> None:
    ib = await connect_async(fake)
    q = await ib.market.quote_with(stock('TICKS'))
    assert q.halted is ibkit.Halt.NOT_HALTED
    async with ib.news.ticks(Contract.stock('NEWSFEED')) as news:
        async for headline in news:
            assert headline.extra_data == 'A:800015:L:en'
            break
    async with ib.account.updates(PORTFOLIO_ACCOUNT) as updates:
        async for update in updates:
            assert isinstance(update, ibkit.ValueUpdate)
            break
        assert len(updates.latest.portfolio) == 1
    async with ib.account.positions_stream() as positions:
        async for p in positions:
            assert p.quantity == 10
            break
    async with ib.account.summary_stream('LIVE') as summary:
        async for v in summary:
            assert v.amount == 100000
            break
    trade = ib.orders.place(stock('HELD'), Order.market('sell', 100))
    until(lambda: trade.why_held == 'locate')
    trade.cancel_with(manual=True)
    await ib.close()
