"""The TWS wire models against the Rust types: every field, the friendly
names, IB's "not set" values, the order builders and ``Trade.modify``."""

from __future__ import annotations

import dataclasses
import datetime as dt
import re
from typing import Any

import ibkit
import pytest
from conftest import Fake, until
from ibkit import (
    AdjustableStop,
    AdjustedStopLimit,
    AdjustedTrail,
    ConditionAction,
    Contract,
    InvalidArgumentError,
    OcaType,
    Order,
    PriceCondition,
    Side,
    TagValue,
    TimeCondition,
    Trail,
    _client,
    _ibkit,
    models,
)

# The Python names that are not the snake_case of the wire name.
FRIENDLY = {
    'Order': {
        'side': 'action',
        'quantity': 'totalQuantity',
        'limit_price': 'lmtPrice',
        'stop_price': 'auxPrice',
    },
    'Execution': {'account': 'acctNumber'},
    'SoftDollarTier': {'value': 'val'},
    'CommissionReport': {'realized_pnl': 'realizedPNL', 'yield_': 'yield_'},
}
# Fields of a model that the Rust dump does not have: the Fill of the new
# API also has the realized P&L, None when TWS sent none.
EXTRA = {'Fill': {'realized_pnl'}}
# The serde tag of the order conditions.
TAG = 'condType'

DEFAULTS: dict[str, dict[str, Any]] = _ibkit.tws_defaults()


def snake(name: str) -> str:
    return re.sub(r'(?<=[a-z0-9])([A-Z])', r'_\1', name).lower()


def test_the_friendly_names_are_the_listed_ones() -> None:
    assert models.FRIENDLY_NAMES == FRIENDLY


@pytest.mark.parametrize('name', sorted(DEFAULTS))
def test_a_model_has_every_field_of_the_rust_type_and_no_other(name: str) -> None:
    cls = vars(models)[name]
    renames = {wire: python for python, wire in FRIENDLY.get(name, {}).items()}
    rust = {renames.get(key, snake(key)) for key in DEFAULTS[name] if key != TAG}
    python = {f.name for f in dataclasses.fields(cls)} - EXTRA.get(name, set())
    assert sorted(rust - python) == [], f'{name} lacks these Rust fields'
    assert sorted(python - rust) == [], f'{name} has fields that Rust does not'
    # The converter writes each field under its Rust name.
    wire_names = {
        key
        for field, key, _, _ in models._layout(cls)
        if field not in EXTRA.get(name, set())
    }  # pyright: ignore[reportPrivateUsage]
    assert wire_names == set(DEFAULTS[name]) - {TAG}


@pytest.mark.parametrize(
    'name', ['Contract', 'ContractDetails', 'OrderState', 'Execution', 'ComboLeg']
)
def test_the_python_defaults_are_the_rust_defaults(name: str) -> None:
    cls = vars(models)[name]
    assert models.from_wire(cls, DEFAULTS[name]) == cls()


def test_not_set_values_read_as_none() -> None:
    rust = DEFAULTS['Order'] | {'action': 'BUY', 'orderType': 'LMT'}
    order = models.from_wire(Order, rust)
    assert order == Order(Side.BUY, 0, 'LMT')
    # UNSET_DOUBLE, UNSET_INTEGER and '' are None.
    assert (order.limit_price, order.min_qty, order.account) == (None, None, None)
    # Values that are not IB's "not set" value stay.
    assert (order.transmit, order.exempt_code, order.open_close) == (True, -1, 'O')
    state = models.from_wire(models.OrderState, DEFAULTS['OrderState'])
    assert (state.commission, state.init_margin_before) == (None, None)


def test_none_is_left_out_so_rust_sends_its_default() -> None:
    wired = models.wire(Order.limit('buy', 100, 150.0))
    assert wired['action'] == 'BUY'
    assert (wired['totalQuantity'], wired['lmtPrice']) == (100, 150.0)
    assert 'auxPrice' not in wired and 'minQty' not in wired
    assert None not in wired.values()


RICH = dataclasses.replace(
    Order.stop_limit('sell', 300, 149.0, 150.0)
    .with_algo(ibkit.Algo.adaptive(ibkit.AdaptivePriority.NORMAL))
    .with_oca('exit-1', OcaType.REDUCE_WITH_BLOCK)
    .with_conditions(
        [
            PriceCondition(con_id=265598, exch='SMART', price=160.0),
            TimeCondition(
                '20260102 15:00:00 US/Eastern', conjunction=ibkit.Conjunction.OR
            ),
        ],
        then=ConditionAction.CANCEL,
        outside_rth=True,
    )
    .with_adjustable_stop(
        AdjustableStop(155.0, AdjustedStopLimit(stop=151.0, limit=150.5))
    ),
    account='DU123456',
    tif='GTC',
    fa_group='Growth',
    fa_method='NetLiq',
    mifid2_decision_maker='DM1',
    hedge_type='D',
    hedge_param='0.5',
    scale_init_level_size=100,
    scale_price_increment=0.05,
    min_qty=50,
    order_combo_legs=(models.OrderComboLeg(1.5),),
    order_misc_options=(TagValue('k', 'v'),),
    compete_against_best_offset='upToMid',
    route_marketable_to_bbo=False,
)


def test_the_builders_set_the_tws_fields() -> None:
    assert (RICH.algo_strategy, RICH.algo_params) == (
        'Adaptive',
        (TagValue('adaptivePriority', 'Normal'),),
    )
    assert (RICH.oca_group, RICH.oca_type) == ('exit-1', 2)
    assert len(RICH.conditions) == 2
    assert (RICH.conditions_cancel_order, RICH.conditions_ignore_rth) == (True, True)
    assert (RICH.trigger_price, RICH.adjusted_order_type) == (155.0, 'STP LMT')
    assert (RICH.adjusted_stop_price, RICH.adjusted_stop_limit_price) == (151.0, 150.5)
    trail = Order.stop('sell', 1, 140).with_adjustable_stop(
        AdjustableStop(150, AdjustedTrail(stop=145, trail=Trail(percent=1.0)))
    )
    assert (trail.adjusted_order_type, trail.adjusted_trailing_amount) == ('TRAIL', 1.0)
    assert trail.adjustable_trailing_unit == 1  # a percent


def test_every_order_field_reaches_rust_and_comes_back(fake: Fake) -> None:
    with ibkit.connect('127.0.0.1', fake.server.port, 1, request_timeout=5) as ib:
        trade = ib.orders.place(Contract.stock('HOLD'), RICH)  # no answer
        placed = fake.last('3')
        back = trade.order
    # Rust sets the ids; every other field is as sent, None included.
    assert dataclasses.replace(back, order_id=0, client_id=0) == RICH
    for value in (
        'Adaptive',
        'exit-1',
        'Growth',
        'DM1',
        '20260102 15:00:00 US/Eastern',
    ):
        assert value in placed, value


def test_modify_changes_any_field(fake: Fake) -> None:
    with ibkit.connect('127.0.0.1', fake.server.port, 1, request_timeout=5) as ib:
        trade = ib.orders.place(Contract.stock('MSFT'), Order.limit('buy', 100, 150))
        trade.modify(quantity=200, good_till_date='20260102 15:00:00 UTC', tif='GTD')
        until(lambda: fake.count('3') == 2)
        resent = fake.last('3')
        assert '20260102 15:00:00 UTC' in resent and 'GTD' in resent and '200' in resent
        assert trade.order.good_till_date == '20260102 15:00:00 UTC'
        # None sends the field as not set.
        trade.modify(limit_price=None)
        with pytest.raises(InvalidArgumentError, match='limit_price=149.5') as e:
            trade.modify(lmt_price=149.5)  # pyright: ignore[reportCallIssue]
        assert 'lmt_price' in str(e.value) and 'good_till_date' in str(e.value)
        with pytest.raises(InvalidArgumentError, match='no changes'):
            trade.modify()


def test_a_fill_has_its_commission_report_once_tws_sends_it() -> None:
    contract = models.wire(Contract.stock('AAPL'))
    execution = {
        'execId': 'e1',
        'side': 'BOT',
        'shares': 100.0,
        'time': '20260102 10:00:00',
    }
    report = {'execId': '', 'commission': 0.0, 'currency': '', 'realizedPNL': 0.0}
    fill: Any = {
        'contract': contract,
        'execution': execution,
        'realizedPnl': None,
        'time': 0,
    }
    assert (
        models.fill_from_wire(fill | {'commissionReport': report}).commission_report
        is None
    )
    reported = report | {'execId': 'e1', 'commission': 1.0, 'currency': 'USD'}
    done = models.fill_from_wire(fill | {'commissionReport': reported})
    assert done.commission_report is not None
    assert (done.commission_report.commission, done.execution.side) == (1.0, Side.BUY)
    assert done.time == dt.datetime(1970, 1, 1, tzinfo=dt.UTC)


def test_modify_sends_only_the_changes_and_keeps_the_other_fields(fake: Fake) -> None:
    assert _client._modified(RICH, {'tif': 'DAY', 'limit_price': None}) == {  # pyright: ignore[reportPrivateUsage]
        'tif': 'DAY',
        'lmtPrice': None,
    }
    with ibkit.connect('127.0.0.1', fake.server.port, 1, request_timeout=5) as ib:
        trade = ib.orders.place(Contract.stock('HOLD'), RICH)  # no answer
        trade.modify(order_ref='second', limit_price=None)
        back = dataclasses.replace(trade.order, order_id=0, client_id=0)
    assert back == dataclasses.replace(RICH, order_ref='second', limit_price=None)


def test_a_short_sale_goes_to_tws_as_sshort_and_reads_back() -> None:
    order = Order.market('sellShort', 100)
    assert models.wire(order)['action'] == 'SSHORT'
    assert (
        models.from_wire(Order, DEFAULTS['Order'] | {'action': 'SSHORT'}).side
        is Side.SELL_SHORT
    )
    assert Side('SSHORT') is Side.SELL_SHORT and Side('SLONG') is Side.SELL
    assert (
        models.from_wire(models.Execution, {'side': 'SSHORT'}).side is Side.SELL_SHORT
    )


def test_a_trade_has_the_order_state_of_the_latest_open_order(fake: Fake) -> None:
    with ibkit.connect('127.0.0.1', fake.server.port, 1, request_timeout=5) as ib:
        held = ib.orders.place(Contract.stock('HOLD'), Order.limit('buy', 1, 1))
        assert held.order_state is None  # TWS sent no open order
        trade = ib.orders.place(Contract.stock('MSFT'), Order.limit('buy', 100, 150))
        until(lambda: trade.order_state is not None)
        state = trade.order_state
        assert state is not None
        assert (state.status, state.commission, state.commission_currency) == (
            'Submitted',
            1.5,
            'USD',
        )
