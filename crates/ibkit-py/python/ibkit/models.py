"""Data of the ibkit API: frozen data classes with snake_case fields.

A number that IB has not sent is ``None``, never NaN or a sentinel. Times
are timezone-aware UTC ``datetime``\\ s and trading dates are ``date``\\ s.
The extension speaks the camelCase serde form of the Rust types;
``from_wire``, ``decode`` and ``wire`` convert between the two for every
class here.
"""

from __future__ import annotations

import dataclasses
import datetime as dt
import functools
import math
import types
import typing
from collections.abc import Callable, Mapping, Sequence
from dataclasses import KW_ONLY, dataclass, field
from enum import Enum, StrEnum
from typing import TYPE_CHECKING, Any, Literal, TypedDict, TypeVar

from . import _ibkit
from ._wire import FillWire, TradeUpdateWire
from .errors import InvalidArgumentError

if TYPE_CHECKING:
    # ibkit.fix imports this module.
    from .fix import Algo

__all__ = [
    'AccountSnapshot',
    'AccountTag',
    'AccountUpdate',
    'AccountValue',
    'AdjustableStop',
    'AdjustedStop',
    'AdjustedStopLimit',
    'AdjustedTrail',
    'AdjustedTrailLimit',
    'AdvisorData',
    'ApiConfig',
    'ApiPrecautions',
    'ApiSettings',
    'Bar',
    'BarSize',
    'BidAskTick',
    'BinaryArticle',
    'Bulletin',
    'BulletinKind',
    'ComboLeg',
    'CommissionReport',
    'CompletedOrder',
    'ConditionAction',
    'ConfigUpdate',
    'ConfigUpdateResult',
    'ConfigWarning',
    'Conjunction',
    'Contract',
    'ContractDescription',
    'ContractDetails',
    'DeltaNeutralContract',
    'DepthExchange',
    'DepthLevel',
    'DisplayCombo',
    'DisplayContract',
    'DisplayEmpty',
    'DisplayGroupContract',
    'Dividends',
    'Efp',
    'Execution',
    'ExecutionCondition',
    'ExecutionFilter',
    'ExerciseAction',
    'FamilyCode',
    'Fill',
    'FillUpdate',
    'GenericTick',
    'Greeks',
    'Halt',
    'HistogramData',
    'IneligibilityReason',
    'LastTick',
    'LockAndExitConfig',
    'LogLevel',
    'MarginCondition',
    'MarginImpact',
    'MarketData',
    'MessageConfig',
    'MidPointTick',
    'NewsArticle',
    'NewsHeadline',
    'NewsProvider',
    'OcaType',
    'OptionChain',
    'Order',
    'OrderAllocation',
    'OrderBook',
    'OrderBound',
    'OrderChanges',
    'OrderComboLeg',
    'OrderCondition',
    'OrderPreview',
    'OrderState',
    'OrderType',
    'OrdersConfig',
    'PercentChangeCondition',
    'Period',
    'PeriodUnit',
    'Pnl',
    'PortfolioItem',
    'PortfolioUpdate',
    'Position',
    'PriceCondition',
    'PriceIncrement',
    'Quote',
    'RtTrade',
    'ScanResult',
    'ScannerSubscription',
    'Schedule',
    'Session',
    'Side',
    'SmartComponent',
    'SmartRoutingConfig',
    'SoftDollarTier',
    'StatusUpdate',
    'TagValue',
    'TextArticle',
    'Tick',
    'TickKind',
    'TimeCondition',
    'TimeInForce',
    'TimeUpdate',
    'TradeStatus',
    'TradeUpdate',
    'Trail',
    'TwsConfig',
    'UserInfo',
    'ValueUpdate',
    'Verify',
    'VerifyAnswer',
    'VerifyChallenge',
    'VolumeCondition',
    'WhatToShow',
    'WshContractEvents',
    'WshFilter',
    'WshFilterEvents',
]

# IB's "not set" values for doubles and integers.
UNSET_DOUBLE: float = 1.7976931348623157e308
UNSET_INTEGER: int = 2147483647

T = TypeVar('T')

#: The serde tag key and tag of each variant class of a tagged union.
_TAGS: dict[type, tuple[str, str]] = {}


def tagged(tag: str, key: str = 'type') -> Callable[[type[T]], type[T]]:
    """Mark a data class as the variant ``tag`` of a union that serde tags
    with the field ``key``."""

    def mark(cls: type[T]) -> type[T]:
        _TAGS[cls] = (key, tag)
        return cls

    return mark


class _Choice(StrEnum):
    @classmethod
    def _missing_(cls, value: object) -> Any:
        choices = ', '.join(repr(m.value) for m in cls)
        first = next(iter(cls))
        raise InvalidArgumentError(
            f'{value!r} is not a {cls.__name__}; pass one of {choices}, '
            f'for example {cls.__name__}.{first.name}'
        )


# ---- enums -----------------------------------------------------------------------


class Side(_Choice):
    """Buy, sell, or sell short (TWS's ``SSHORT``: a short sale that names
    its locate in ``short_sale_slot`` and ``designated_location``; for
    institutional accounts). TWS's spellings (``'BUY'``, ``'BOT'``,
    ``'SELL'``, ``'SLD'``, ``'SSHORT'``, and ``'SLONG'`` as sell) are
    accepted too."""

    BUY = 'buy'
    SELL = 'sell'
    SELL_SHORT = 'sellShort'

    @classmethod
    def _missing_(cls, value: object) -> Any:
        match value:
            case 'BUY' | 'BOT':
                return cls.BUY
            case 'SELL' | 'SLD' | 'SLONG':
                return cls.SELL
            case 'SSHORT':
                return cls.SELL_SHORT
        return super()._missing_(value)


#: TWS's action of each side.
_TWS_ACTIONS: dict[Side, str] = {
    Side.BUY: 'BUY',
    Side.SELL: 'SELL',
    Side.SELL_SHORT: 'SSHORT',
}


class MarketData(_Choice):
    """Which market data TWS sends. Delayed data needs no market data
    subscription; frozen data is the last value from the close."""

    LIVE = 'live'
    FROZEN = 'frozen'
    DELAYED = 'delayed'
    DELAYED_FROZEN = 'delayedFrozen'


class TradeStatus(_Choice):
    """Where an order is in its life. ``FILLED``, ``CANCELLED`` and
    ``INACTIVE`` are final."""

    PENDING_SUBMIT = 'pendingSubmit'
    PRE_SUBMITTED = 'preSubmitted'
    SUBMITTED = 'submitted'
    PENDING_CANCEL = 'pendingCancel'
    FILLED = 'filled'
    CANCELLED = 'cancelled'
    INACTIVE = 'inactive'


class OrderType(_Choice):
    MARKET = 'MKT'
    LIMIT = 'LMT'
    STOP = 'STP'
    STOP_LIMIT = 'STP LMT'


class TimeInForce(_Choice):
    DAY = 'DAY'
    GTC = 'GTC'
    IOC = 'IOC'
    GTD = 'GTD'
    OPG = 'OPG'
    FOK = 'FOK'


class GenericTick(_Choice):
    """Extra market data for ``market.stream(generic_ticks=...)``; each one
    fills ``Quote`` fields that are ``None`` without it (the field docs
    name the tick). News headlines are ``news.ticks``."""

    OPTION_VOLUME = 'optionVolume'
    """100: ``call_volume`` and ``put_volume`` of the options on the contract."""
    OPTION_OPEN_INTEREST = 'optionOpenInterest'
    """101: ``call_open_interest`` and ``put_open_interest``."""
    HISTORICAL_VOLATILITY = 'historicalVolatility'
    """104: ``historical_vol``, the 30-day historical volatility."""
    AVERAGE_OPTION_VOLUME = 'averageOptionVolume'
    """105: ``average_option_volume``."""
    OPTION_IMPLIED_VOLATILITY = 'optionImpliedVolatility'
    """106: ``implied_vol``, the 30-day implied volatility of the options."""
    INDEX_FUTURE_PREMIUM = 'indexFuturePremium'
    """162: ``index_future_premium``."""
    MISCELLANEOUS_STATS = 'miscellaneousStats'
    """165: the 13, 26 and 52-week lows and highs and ``average_volume``."""
    CREDITMAN_MARK_PRICE = 'creditmanMarkPrice'
    """221: ``creditman_mark_price`` (IB: not currently available)."""
    AUCTION_VALUES = 'auctionValues'
    """225: ``auction_volume``, ``auction_price``, ``auction_imbalance`` and
    ``regulatory_imbalance``."""
    MARK_PRICE = 'markPrice'
    """232: ``mark_price``."""
    RT_VOLUME = 'rtVolume'
    """233: ``rt_volume``, the time and sales feed."""
    SHORTABLE = 'shortable'
    """236: ``shortable`` and ``shortable_shares``."""
    FUNDAMENTAL_RATIOS = 'fundamentalRatios'
    """258: ``fundamental_ratios``."""
    TRADE_COUNT = 'tradeCount'
    """293: ``trade_count``, trades today."""
    TRADE_RATE = 'tradeRate'
    """294: ``trade_rate``, trades per minute."""
    VOLUME_RATE = 'volumeRate'
    """295: ``volume_rate``, shares per minute."""
    LAST_RTH_TRADE = 'lastRthTrade'
    """318: ``last_rth_trade``."""
    RT_TRADE_VOLUME = 'rtTradeVolume'
    """375: ``rt_trade_volume``, time and sales without unreportable trades."""
    RT_HISTORICAL_VOLATILITY = 'rtHistoricalVolatility'
    """411: ``rt_historical_vol``."""
    IB_DIVIDENDS = 'ibDividends'
    """456: ``dividends``."""
    BOND_FACTOR_MULTIPLIER = 'bondFactorMultiplier'
    """460: ``bond_factor_multiplier``."""
    ETF_NAV_BID_ASK = 'etfNavBidAsk'
    """576: ``etf_nav_bid`` and ``etf_nav_ask``."""
    ETF_NAV_LAST = 'etfNavLast'
    """577: ``etf_nav_last``."""
    ETF_NAV_CLOSE = 'etfNavClose'
    """578: ``etf_nav_close`` and ``etf_nav_prior_close``."""
    IPO_PRICES = 'ipoPrices'
    """586: ``estimated_ipo_midpoint`` and ``final_ipo_last``."""
    FUTURES_OPEN_INTEREST = 'futuresOpenInterest'
    """588: ``futures_open_interest``."""
    SHORT_TERM_VOLUME = 'shortTermVolume'
    """595: the short-term volumes of 3, 5 and 10 minutes."""
    ETF_NAV_HIGH_LOW = 'etfNavHighLow'
    """614: ``etf_nav_high`` and ``etf_nav_low``."""
    CREDITMAN_SLOW_MARK_PRICE = 'creditmanSlowMarkPrice'
    """619: ``creditman_slow_mark_price``."""
    ETF_FROZEN_NAV_LAST = 'etfFrozenNavLast'
    """623: ``etf_frozen_nav_last``."""
    ODD_LOT = 'oddLot'
    """787: the odd-lot quote (server version 225 or newer)."""


class TickKind(_Choice):
    """Which tick-by-tick data ``market.ticks`` streams."""

    LAST = 'last'
    """Trades that count for the last price."""
    ALL_LAST = 'allLast'
    """Every trade, also those outside the last price (odd lots, ...)."""
    BID_ASK = 'bidAsk'
    MID_POINT = 'midPoint'


class BarSize(_Choice):
    SEC_1 = 'sec1'
    SEC_5 = 'sec5'
    SEC_10 = 'sec10'
    SEC_15 = 'sec15'
    SEC_30 = 'sec30'
    MIN_1 = 'min1'
    MIN_2 = 'min2'
    MIN_3 = 'min3'
    MIN_5 = 'min5'
    MIN_10 = 'min10'
    MIN_15 = 'min15'
    MIN_20 = 'min20'
    MIN_30 = 'min30'
    HOUR_1 = 'hour1'
    HOUR_2 = 'hour2'
    HOUR_3 = 'hour3'
    HOUR_4 = 'hour4'
    HOUR_8 = 'hour8'
    DAY = 'day'
    WEEK = 'week'
    MONTH = 'month'


class WhatToShow(_Choice):
    """Which prices bars or ticks are made of."""

    TRADES = 'trades'
    MIDPOINT = 'midpoint'
    BID = 'bid'
    ASK = 'ask'
    BID_ASK = 'bidAsk'
    ADJUSTED_LAST = 'adjustedLast'
    """Trades adjusted for splits and dividends."""
    HISTORICAL_VOLATILITY = 'historicalVolatility'
    OPTION_IMPLIED_VOLATILITY = 'optionImpliedVolatility'
    REBATE_RATE = 'rebateRate'
    FEE_RATE = 'feeRate'
    YIELD_BID = 'yieldBid'
    YIELD_ASK = 'yieldAsk'
    YIELD_BID_ASK = 'yieldBidAsk'
    YIELD_LAST = 'yieldLast'
    AGG_TRADES = 'aggTrades'
    """Aggregated trades, for crypto."""


class PeriodUnit(_Choice):
    SECONDS = 'seconds'
    DAYS = 'days'
    WEEKS = 'weeks'
    MONTHS = 'months'
    YEARS = 'years'


class AccountTag(_Choice):
    """A tag of the account summary. ``LEDGER`` and ``LEDGER_ALL`` give the
    cash ledger (TWS answers with tags such as ``CashBalance``)."""

    ACCOUNT_TYPE = 'accountType'
    NET_LIQUIDATION = 'netLiquidation'
    TOTAL_CASH_VALUE = 'totalCashValue'
    SETTLED_CASH = 'settledCash'
    ACCRUED_CASH = 'accruedCash'
    BUYING_POWER = 'buyingPower'
    EQUITY_WITH_LOAN_VALUE = 'equityWithLoanValue'
    PREVIOUS_DAY_EQUITY_WITH_LOAN_VALUE = 'previousDayEquityWithLoanValue'
    GROSS_POSITION_VALUE = 'grossPositionValue'
    REG_T_EQUITY = 'regTEquity'
    REG_T_MARGIN = 'regTMargin'
    SMA = 'sma'
    INIT_MARGIN_REQ = 'initMarginReq'
    MAINT_MARGIN_REQ = 'maintMarginReq'
    AVAILABLE_FUNDS = 'availableFunds'
    EXCESS_LIQUIDITY = 'excessLiquidity'
    CUSHION = 'cushion'
    FULL_INIT_MARGIN_REQ = 'fullInitMarginReq'
    FULL_MAINT_MARGIN_REQ = 'fullMaintMarginReq'
    FULL_AVAILABLE_FUNDS = 'fullAvailableFunds'
    FULL_EXCESS_LIQUIDITY = 'fullExcessLiquidity'
    LOOK_AHEAD_NEXT_CHANGE = 'lookAheadNextChange'
    LOOK_AHEAD_INIT_MARGIN_REQ = 'lookAheadInitMarginReq'
    LOOK_AHEAD_MAINT_MARGIN_REQ = 'lookAheadMaintMarginReq'
    LOOK_AHEAD_AVAILABLE_FUNDS = 'lookAheadAvailableFunds'
    LOOK_AHEAD_EXCESS_LIQUIDITY = 'lookAheadExcessLiquidity'
    HIGHEST_SEVERITY = 'highestSeverity'
    DAY_TRADES_REMAINING = 'dayTradesRemaining'
    DAY_TRADES_REMAINING_T1 = 'dayTradesRemainingT1'
    DAY_TRADES_REMAINING_T2 = 'dayTradesRemainingT2'
    DAY_TRADES_REMAINING_T3 = 'dayTradesRemainingT3'
    DAY_TRADES_REMAINING_T4 = 'dayTradesRemainingT4'
    LEVERAGE = 'leverage'
    LEDGER = 'ledger'
    LEDGER_ALL = 'ledgerAll'


class ExerciseAction(_Choice):
    EXERCISE = 'exercise'
    LAPSE = 'lapse'
    """Let the option expire unexercised."""


class LogLevel(_Choice):
    """How much TWS writes to its API log."""

    SYSTEM = 'system'
    ERROR = 'error'
    WARNING = 'warning'
    INFORMATION = 'information'
    DETAIL = 'detail'


class AdvisorData(_Choice):
    """Which part of the financial advisor configuration to read or
    replace. TWS refuses ``PROFILES`` from server version 177."""

    GROUPS = 'groups'
    PROFILES = 'profiles'
    ALIASES = 'aliases'


class BulletinKind(_Choice):
    REGULAR = 'regular'
    EXCHANGE_UNAVAILABLE = 'exchangeUnavailable'
    """The exchange cannot be traded now."""
    EXCHANGE_AVAILABLE = 'exchangeAvailable'
    """The exchange can be traded again."""


SideLike = Side | Literal['buy', 'sell', 'sellShort', 'BUY', 'SELL', 'SSHORT']


# ---- contracts -----------------------------------------------------------------


@dataclass(slots=True, frozen=True)
class TagValue:
    tag: str
    value: str


@dataclass(slots=True, frozen=True)
class ComboLeg:
    """One leg of a combination (BAG) contract."""

    # BEGIN fields generated by scripts/gen_tws_models.py
    con_id: int = 0
    ratio: int = 0
    action: str | None = None
    exchange: str | None = None
    open_close: int = 0
    short_sale_slot: int = 0
    designated_location: str | None = None
    exempt_code: int = -1
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class DeltaNeutralContract:
    """The delta neutral hedge of a contract."""

    # BEGIN fields generated by scripts/gen_tws_models.py
    con_id: int = 0
    delta: float = 0.0
    price: float = 0.0
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class Contract:
    """A financial instrument. Build one with ``Contract.stock`` (or
    ``option``, ``future``, ``forex``) and resolve it with
    ``client.contracts.resolve`` to get its ``con_id``."""

    # BEGIN fields generated by scripts/gen_tws_models.py
    con_id: int = 0
    symbol: str | None = None
    sec_type: str | None = None
    last_trade_date_or_contract_month: str | None = None
    last_trade_date: str | None = None
    """Filled by the server at version 182 and later."""
    strike: float = 0.0
    right: str | None = None
    multiplier: str | None = None
    exchange: str | None = None
    primary_exchange: str | None = None
    currency: str | None = None
    local_symbol: str | None = None
    trading_class: str | None = None
    include_expired: bool = False
    sec_id_type: str | None = None
    sec_id: str | None = None
    description: str | None = None
    issuer_id: str | None = None
    combo_legs_descrip: str | None = None
    combo_legs: tuple[ComboLeg, ...] = ()
    delta_neutral_contract: DeltaNeutralContract | None = None
    # END fields generated by scripts/gen_tws_models.py

    @classmethod
    def stock(
        cls, symbol: str, exchange: str = 'SMART', currency: str = 'USD'
    ) -> Contract:
        return cls(symbol=symbol, sec_type='STK', exchange=exchange, currency=currency)

    @classmethod
    def option(
        cls,
        symbol: str,
        expiry: str,
        strike: float,
        right: Literal['C', 'P', 'CALL', 'PUT'],
        exchange: str = 'SMART',
        currency: str = 'USD',
    ) -> Contract:
        """An option; ``expiry`` is ``'YYYYMMDD'`` (or the month
        ``'YYYYMM'``)."""
        return cls(
            symbol=symbol,
            sec_type='OPT',
            last_trade_date_or_contract_month=expiry,
            strike=strike,
            right=right,
            exchange=exchange,
            currency=currency,
        )

    @classmethod
    def future(
        cls,
        symbol: str,
        expiry: str,
        exchange: str,
        currency: str = 'USD',
    ) -> Contract:
        """A future; ``expiry`` is ``'YYYYMMDD'`` or the contract month
        ``'YYYYMM'``."""
        return cls(
            symbol=symbol,
            sec_type='FUT',
            last_trade_date_or_contract_month=expiry,
            exchange=exchange,
            currency=currency,
        )

    @classmethod
    def forex(cls, pair: str, exchange: str = 'IDEALPRO') -> Contract:
        """A currency pair such as ``'EURUSD'`` (base, then quote currency)."""
        if len(pair) != 6 or not pair.isalpha():
            raise InvalidArgumentError(
                f'forex pair {pair!r} is not six letters; pass the base and '
                "quote currency together, for example Contract.forex('EURUSD')"
            )
        return cls(
            symbol=pair[:3].upper(),
            sec_type='CASH',
            exchange=exchange,
            currency=pair[3:].upper(),
        )


@dataclass(slots=True, frozen=True)
class IneligibilityReason:
    """Why a contract cannot be traded."""

    # BEGIN fields generated by scripts/gen_tws_models.py
    id: str | None = None
    description: str | None = None
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class ContractDetails:
    # BEGIN fields generated by scripts/gen_tws_models.py
    contract: Contract = Contract()
    market_name: str | None = None
    min_tick: float = 0.0
    order_types: str | None = None
    valid_exchanges: str | None = None
    price_magnifier: int = 0
    under_con_id: int = 0
    long_name: str | None = None
    contract_month: str | None = None
    industry: str | None = None
    category: str | None = None
    subcategory: str | None = None
    time_zone_id: str | None = None
    trading_hours: str | None = None
    liquid_hours: str | None = None
    ev_rule: str | None = None
    ev_multiplier: int = 0
    agg_group: int = 0
    under_symbol: str | None = None
    under_sec_type: str | None = None
    market_rule_ids: str | None = None
    """Comma-separated, one per exchange of ``valid_exchanges``; read one with ``client.contracts.market_rule``."""
    sec_id_list: tuple[TagValue, ...] = ()
    real_expiration_date: str | None = None
    last_trade_time: str | None = None
    stock_type: str | None = None
    min_size: float = 0.0
    size_increment: float = 0.0
    suggested_size_increment: float = 0.0
    cusip: str | None = None
    ratings: str | None = None
    desc_append: str | None = None
    bond_type: str | None = None
    coupon_type: str | None = None
    callable: bool = False
    putable: bool = False
    coupon: float = 0.0
    convertible: bool = False
    maturity: str | None = None
    issue_date: str | None = None
    next_option_date: str | None = None
    next_option_type: str | None = None
    next_option_partial: bool = False
    notes: str | None = None
    fund_name: str | None = None
    fund_family: str | None = None
    fund_type: str | None = None
    fund_front_load: str | None = None
    fund_back_load: str | None = None
    fund_back_load_time_interval: str | None = None
    fund_management_fee: str | None = None
    fund_closed: bool = False
    fund_closed_for_new_investors: bool = False
    fund_closed_for_new_money: bool = False
    fund_notify_amount: str | None = None
    fund_minimum_initial_purchase: str | None = None
    fund_subsequent_minimum_purchase: str | None = None
    fund_blue_sky_states: str | None = None
    fund_blue_sky_territories: str | None = None
    fund_distribution_policy_indicator: str | None = None
    fund_asset_type: str | None = None
    ineligibility_reason_list: tuple[IneligibilityReason, ...] = ()
    event_contract1: str | None = None
    event_contract_description1: str | None = None
    event_contract_description2: str | None = None
    min_algo_size: float = 0.0
    last_price_precision: float = 0.0
    last_size_precision: float = 0.0
    settlement_method: str | None = None
    """``'Physical'`` or ``'Cash'`` settlement on expiry (TWS API 10.52+)."""
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class ContractDescription:
    # BEGIN fields generated by scripts/gen_tws_models.py
    contract: Contract = Contract()
    derivative_sec_types: tuple[str, ...] = ()
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class OptionChain:
    """The options on one underlying at one exchange."""

    exchange: str
    underlying_con_id: int
    trading_class: str
    multiplier: float | None
    expirations: tuple[dt.date, ...]
    """Earliest first."""
    strikes: tuple[float, ...]
    """Lowest first."""


@dataclass(slots=True, frozen=True)
class PriceIncrement:
    """From ``low_edge`` up, prices move in steps of ``increment``."""

    low_edge: float
    increment: float


@dataclass(slots=True, frozen=True)
class SmartComponent:
    """An exchange that SMART routes to; ``exchange_letter`` is the code in
    ``Quote.bbo_exchange``."""

    bit_number: int
    exchange: str
    exchange_letter: str


# ---- orders --------------------------------------------------------------------


@dataclass(slots=True, frozen=True)
class SoftDollarTier:
    # BEGIN fields generated by scripts/gen_tws_models.py
    name: str | None = None
    value: str | None = None
    display_name: str | None = None
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class OrderComboLeg:
    """The price of one leg of a combination order."""

    # BEGIN fields generated by scripts/gen_tws_models.py
    price: float | None = None
    # END fields generated by scripts/gen_tws_models.py


class Conjunction(_Choice):
    """How an order condition joins the next one."""

    AND = 'a'
    OR = 'o'


@tagged('1', 'condType')
@dataclass(slots=True, frozen=True)
class PriceCondition:
    """The price of contract ``con_id`` at ``exch`` is above (``is_more``)
    or below ``price``."""

    con_id: int
    exch: str
    price: float
    is_more: bool = True
    trigger_method: int = 0
    """How TWS reads the price: 0 default, 1 double bid/ask, 2 last, 3
    double last, 4 bid/ask, 7 last or bid/ask, 8 midpoint."""
    conjunction: Conjunction = Conjunction.AND


@tagged('3', 'condType')
@dataclass(slots=True, frozen=True)
class TimeCondition:
    time: str
    """``'yyyymmdd hh:mm:ss'`` with a time zone, as TWS writes it."""
    is_more: bool = True
    conjunction: Conjunction = Conjunction.AND


@tagged('4', 'condType')
@dataclass(slots=True, frozen=True)
class MarginCondition:
    percent: int
    """The margin cushion, in percent."""
    is_more: bool = True
    conjunction: Conjunction = Conjunction.AND


@tagged('5', 'condType')
@dataclass(slots=True, frozen=True)
class ExecutionCondition:
    """An execution of ``symbol`` (``sec_type``) at ``exch``."""

    sec_type: str
    exch: str
    symbol: str
    conjunction: Conjunction = Conjunction.AND


@tagged('6', 'condType')
@dataclass(slots=True, frozen=True)
class VolumeCondition:
    con_id: int
    exch: str
    volume: int
    is_more: bool = True
    conjunction: Conjunction = Conjunction.AND


@tagged('7', 'condType')
@dataclass(slots=True, frozen=True)
class PercentChangeCondition:
    """The price of ``con_id`` changed by ``change_percent`` since the last
    close."""

    con_id: int
    exch: str
    change_percent: float
    is_more: bool = True
    conjunction: Conjunction = Conjunction.AND


OrderCondition = (
    PriceCondition
    | TimeCondition
    | MarginCondition
    | ExecutionCondition
    | VolumeCondition
    | PercentChangeCondition
)


class OcaType(_Choice):
    """What the other orders of a one-cancels-all group do when one fills."""

    CANCEL_WITH_BLOCK = 'cancelWithBlock'
    """Cancel them; the fill blocks them first (TWS ``ocaType`` 1)."""
    REDUCE_WITH_BLOCK = 'reduceWithBlock'
    """Reduce their size by the filled quantity, with block (2)."""
    REDUCE_NON_BLOCK = 'reduceNonBlock'
    """Reduce their size, without block (3)."""


class ConditionAction(_Choice):
    """What met order conditions do."""

    SUBMIT = 'submit'
    CANCEL = 'cancel'


@dataclass(slots=True, frozen=True)
class Trail:
    """A trailing amount: ``Trail(amount=0.5)`` (a price offset) or
    ``Trail(percent=1.0)``."""

    amount: float | None = None
    percent: float | None = None

    def __post_init__(self) -> None:
        if (self.amount is None) == (self.percent is None):
            raise InvalidArgumentError(
                f'Trail got amount={self.amount} and percent={self.percent}; give '
                'one of them, for example Trail(amount=0.5) or Trail(percent=1.0)'
            )


@tagged('stop')
@dataclass(slots=True, frozen=True)
class AdjustedStop:
    stop: float


@tagged('stopLimit')
@dataclass(slots=True, frozen=True)
class AdjustedStopLimit:
    stop: float
    limit: float


@tagged('trail')
@dataclass(slots=True, frozen=True)
class AdjustedTrail:
    stop: float
    trail: Trail


@tagged('trailLimit')
@dataclass(slots=True, frozen=True)
class AdjustedTrailLimit:
    stop: float
    limit: float
    trail: Trail


@dataclass(slots=True, frozen=True)
class AdjustableStop:
    """When the price reaches ``trigger``, the stop order becomes
    ``adjusted``."""

    trigger: float
    adjusted: AdjustedStop | AdjustedStopLimit | AdjustedTrail | AdjustedTrailLimit


@dataclass(slots=True, frozen=True)
class Order:
    """An order to send with ``client.orders.place``: every field of TWS's
    order. Build one with ``Order.market``, ``Order.limit``, ``Order.stop``
    or ``Order.stop_limit``, add IB features with the ``with_`` methods
    (``with_algo``, ``with_oca``, ``with_conditions``,
    ``with_adjustable_stop``), and set any other field with
    ``dataclasses.replace``. ``None`` is "not set": ibkit sends TWS's
    default for it."""

    # BEGIN fields generated by scripts/gen_tws_models.py
    side: Side
    quantity: float
    """TWS's ``totalQuantity``."""
    order_type: OrderType | str = OrderType.MARKET
    limit_price: float | None = None
    """TWS's ``lmtPrice``."""
    stop_price: float | None = None
    """TWS's ``auxPrice``: the stop price, or the offset or trailing amount of the order types that take one."""
    _: KW_ONLY
    order_id: int = 0
    client_id: int = 0
    perm_id: int = 0
    tif: TimeInForce | str | None = None
    active_start_time: str | None = None
    active_stop_time: str | None = None
    oca_group: str | None = None
    oca_type: int = 0
    order_ref: str | None = None
    transmit: bool = True
    parent_id: int = 0
    block_order: bool = False
    sweep_to_fill: bool = False
    display_size: int = 0
    trigger_method: int = 0
    outside_rth: bool = False
    hidden: bool = False
    good_after_time: str | None = None
    good_till_date: str | None = None
    rule80_a: str | None = None
    all_or_none: bool = False
    min_qty: int | None = None
    percent_offset: float | None = None
    override_percentage_constraints: bool = False
    trail_stop_price: float | None = None
    trailing_percent: float | None = None
    fa_group: str | None = None
    fa_profile: str | None = None
    fa_method: str | None = None
    fa_percentage: str | None = None
    designated_location: str | None = None
    open_close: str = 'O'
    origin: int = 0
    short_sale_slot: int = 0
    exempt_code: int = -1
    discretionary_amt: float = 0.0
    e_trade_only: bool = False
    firm_quote_only: bool = False
    nbbo_price_cap: float | None = None
    opt_out_smart_routing: bool = False
    auction_strategy: int = 0
    starting_price: float | None = None
    stock_ref_price: float | None = None
    delta: float | None = None
    stock_range_lower: float | None = None
    stock_range_upper: float | None = None
    randomize_price: bool = False
    randomize_size: bool = False
    volatility: float | None = None
    volatility_type: int | None = None
    delta_neutral_order_type: str | None = None
    delta_neutral_aux_price: float | None = None
    delta_neutral_con_id: int = 0
    delta_neutral_settling_firm: str | None = None
    delta_neutral_clearing_account: str | None = None
    delta_neutral_clearing_intent: str | None = None
    delta_neutral_open_close: str | None = None
    delta_neutral_short_sale: bool = False
    delta_neutral_short_sale_slot: int = 0
    delta_neutral_designated_location: str | None = None
    continuous_update: bool = False
    reference_price_type: int | None = None
    basis_points: float | None = None
    basis_points_type: int | None = None
    scale_init_level_size: int | None = None
    scale_subs_level_size: int | None = None
    scale_price_increment: float | None = None
    scale_price_adjust_value: float | None = None
    scale_price_adjust_interval: int | None = None
    scale_profit_offset: float | None = None
    scale_auto_reset: bool = False
    scale_init_position: int | None = None
    scale_init_fill_qty: int | None = None
    scale_random_percent: bool = False
    scale_table: str | None = None
    hedge_type: str | None = None
    hedge_param: str | None = None
    hedge_max_size: int | None = None
    account: str | None = None
    settling_firm: str | None = None
    clearing_account: str | None = None
    clearing_intent: str | None = None
    algo_strategy: str | None = None
    algo_params: tuple[TagValue, ...] = ()
    smart_combo_routing_params: tuple[TagValue, ...] = ()
    algo_id: str | None = None
    what_if: bool = False
    not_held: bool = False
    solicited: bool = False
    model_code: str | None = None
    order_combo_legs: tuple[OrderComboLeg, ...] = ()
    order_misc_options: tuple[TagValue, ...] = ()
    reference_contract_id: int = 0
    pegged_change_amount: float = 0.0
    is_pegged_change_amount_decrease: bool = False
    reference_change_amount: float = 0.0
    reference_exchange_id: str | None = None
    adjusted_order_type: str | None = None
    trigger_price: float | None = None
    adjusted_stop_price: float | None = None
    adjusted_stop_limit_price: float | None = None
    adjusted_trailing_amount: float | None = None
    adjustable_trailing_unit: int = 0
    lmt_price_offset: float | None = None
    conditions: tuple[OrderCondition, ...] = ()
    conditions_cancel_order: bool = False
    conditions_ignore_rth: bool = False
    conditions_include_overnight: bool = False
    ext_operator: str | None = None
    soft_dollar_tier: SoftDollarTier = SoftDollarTier()
    cash_qty: float | None = None
    mifid2_decision_maker: str | None = None
    mifid2_decision_algo: str | None = None
    mifid2_execution_trader: str | None = None
    mifid2_execution_algo: str | None = None
    dont_use_auto_price_for_hedge: bool = False
    is_oms_container: bool = False
    discretionary_up_to_limit_price: bool = False
    auto_cancel_date: str | None = None
    filled_quantity: float | None = None
    ref_futures_con_id: int = 0
    auto_cancel_parent: bool = False
    shareholder: str | None = None
    imbalance_only: bool = False
    route_marketable_to_bbo: bool | None = None
    parent_perm_id: int = 0
    use_price_mgmt_algo: bool | None = None
    duration: int | None = None
    post_to_ats: int | None = None
    advanced_error_override: str | None = None
    manual_order_time: str | None = None
    min_trade_qty: int | None = None
    min_compete_size: int | None = None
    compete_against_best_offset: float | Literal['upToMid'] | None = None
    mid_offset_at_whole: float | None = None
    mid_offset_at_half: float | None = None
    customer_account: str | None = None
    professional_customer: bool = False
    bond_accrued_interest: str | None = None
    include_overnight: bool = False
    manual_order_indicator: int | None = None
    submitter: str | None = None
    post_only: bool = False
    allow_pre_open: bool = False
    ignore_open_auction: bool = False
    deactivate: bool = False
    seek_price_improvement: bool | None = None
    what_if_type: int | None = None
    sl_order_id: int | None = None
    sl_order_type: str | None = None
    pt_order_id: int | None = None
    pt_order_type: str | None = None
    # END fields generated by scripts/gen_tws_models.py

    @classmethod
    def market(cls, side: SideLike, quantity: float) -> Order:
        return cls(Side(side), quantity, OrderType.MARKET)

    @classmethod
    def limit(cls, side: SideLike, quantity: float, price: float) -> Order:
        return cls(Side(side), quantity, OrderType.LIMIT, limit_price=price)

    @classmethod
    def stop(cls, side: SideLike, quantity: float, stop_price: float) -> Order:
        return cls(Side(side), quantity, OrderType.STOP, stop_price=stop_price)

    @classmethod
    def stop_limit(
        cls, side: SideLike, quantity: float, limit_price: float, stop_price: float
    ) -> Order:
        return cls(
            Side(side),
            quantity,
            OrderType.STOP_LIMIT,
            limit_price=limit_price,
            stop_price=stop_price,
        )

    # ---- IB features (each returns a new order) ------------------------------
    # They are the order features of the Rust core (``ibkit_fix::IbOrder``),
    # which set TWS's order fields; ``ibkit.fix.Order`` has the same ones.

    def _feature(self, method: str, *args: object) -> Order:
        built = _ibkit.fix_order(method, wire(self), [wire(a) for a in args])
        return from_wire(Order, built)

    def with_algo(self, algo: Algo) -> Order:
        """Run the order by an IB algo, for example
        ``order.with_algo(Algo.adaptive(AdaptivePriority.NORMAL))``."""
        return self._feature('algo', algo)

    def with_oca(self, group: str, kind: OcaType) -> Order:
        """Put the order in the one-cancels-all group ``group``: when one
        order of the group fills, ``kind`` cancels or reduces the others."""
        return self._feature('oca', group, OcaType(kind))

    def with_conditions(
        self,
        conditions: Sequence[OrderCondition],
        then: ConditionAction = ConditionAction.SUBMIT,
        outside_rth: bool = False,
    ) -> Order:
        """Submit (or cancel) the order when the conditions are met; the
        conditions name their contract by ``con_id``. With
        ``outside_rth``, TWS also checks them outside regular trading
        hours."""
        return self._feature(
            'conditions', tuple(conditions), ConditionAction(then), outside_rth
        )

    def with_adjustable_stop(self, stop: AdjustableStop) -> Order:
        """Change the stop order to ``stop.adjusted`` when the price reaches
        ``stop.trigger``."""
        return self._feature('adjustable_stop', stop)


class OrderChanges(TypedDict, total=False):
    """The keyword arguments of ``Trade.modify``: any fields of ``Order``."""

    # BEGIN fields generated by scripts/gen_tws_models.py
    side: Side
    quantity: float
    order_type: OrderType | str
    limit_price: float | None
    stop_price: float | None
    order_id: int
    client_id: int
    perm_id: int
    tif: TimeInForce | str | None
    active_start_time: str | None
    active_stop_time: str | None
    oca_group: str | None
    oca_type: int
    order_ref: str | None
    transmit: bool
    parent_id: int
    block_order: bool
    sweep_to_fill: bool
    display_size: int
    trigger_method: int
    outside_rth: bool
    hidden: bool
    good_after_time: str | None
    good_till_date: str | None
    rule80_a: str | None
    all_or_none: bool
    min_qty: int | None
    percent_offset: float | None
    override_percentage_constraints: bool
    trail_stop_price: float | None
    trailing_percent: float | None
    fa_group: str | None
    fa_profile: str | None
    fa_method: str | None
    fa_percentage: str | None
    designated_location: str | None
    open_close: str
    origin: int
    short_sale_slot: int
    exempt_code: int
    discretionary_amt: float
    e_trade_only: bool
    firm_quote_only: bool
    nbbo_price_cap: float | None
    opt_out_smart_routing: bool
    auction_strategy: int
    starting_price: float | None
    stock_ref_price: float | None
    delta: float | None
    stock_range_lower: float | None
    stock_range_upper: float | None
    randomize_price: bool
    randomize_size: bool
    volatility: float | None
    volatility_type: int | None
    delta_neutral_order_type: str | None
    delta_neutral_aux_price: float | None
    delta_neutral_con_id: int
    delta_neutral_settling_firm: str | None
    delta_neutral_clearing_account: str | None
    delta_neutral_clearing_intent: str | None
    delta_neutral_open_close: str | None
    delta_neutral_short_sale: bool
    delta_neutral_short_sale_slot: int
    delta_neutral_designated_location: str | None
    continuous_update: bool
    reference_price_type: int | None
    basis_points: float | None
    basis_points_type: int | None
    scale_init_level_size: int | None
    scale_subs_level_size: int | None
    scale_price_increment: float | None
    scale_price_adjust_value: float | None
    scale_price_adjust_interval: int | None
    scale_profit_offset: float | None
    scale_auto_reset: bool
    scale_init_position: int | None
    scale_init_fill_qty: int | None
    scale_random_percent: bool
    scale_table: str | None
    hedge_type: str | None
    hedge_param: str | None
    hedge_max_size: int | None
    account: str | None
    settling_firm: str | None
    clearing_account: str | None
    clearing_intent: str | None
    algo_strategy: str | None
    algo_params: tuple[TagValue, ...]
    smart_combo_routing_params: tuple[TagValue, ...]
    algo_id: str | None
    what_if: bool
    not_held: bool
    solicited: bool
    model_code: str | None
    order_combo_legs: tuple[OrderComboLeg, ...]
    order_misc_options: tuple[TagValue, ...]
    reference_contract_id: int
    pegged_change_amount: float
    is_pegged_change_amount_decrease: bool
    reference_change_amount: float
    reference_exchange_id: str | None
    adjusted_order_type: str | None
    trigger_price: float | None
    adjusted_stop_price: float | None
    adjusted_stop_limit_price: float | None
    adjusted_trailing_amount: float | None
    adjustable_trailing_unit: int
    lmt_price_offset: float | None
    conditions: tuple[OrderCondition, ...]
    conditions_cancel_order: bool
    conditions_ignore_rth: bool
    conditions_include_overnight: bool
    ext_operator: str | None
    soft_dollar_tier: SoftDollarTier
    cash_qty: float | None
    mifid2_decision_maker: str | None
    mifid2_decision_algo: str | None
    mifid2_execution_trader: str | None
    mifid2_execution_algo: str | None
    dont_use_auto_price_for_hedge: bool
    is_oms_container: bool
    discretionary_up_to_limit_price: bool
    auto_cancel_date: str | None
    filled_quantity: float | None
    ref_futures_con_id: int
    auto_cancel_parent: bool
    shareholder: str | None
    imbalance_only: bool
    route_marketable_to_bbo: bool | None
    parent_perm_id: int
    use_price_mgmt_algo: bool | None
    duration: int | None
    post_to_ats: int | None
    advanced_error_override: str | None
    manual_order_time: str | None
    min_trade_qty: int | None
    min_compete_size: int | None
    compete_against_best_offset: float | Literal['upToMid'] | None
    mid_offset_at_whole: float | None
    mid_offset_at_half: float | None
    customer_account: str | None
    professional_customer: bool
    bond_accrued_interest: str | None
    include_overnight: bool
    manual_order_indicator: int | None
    submitter: str | None
    post_only: bool
    allow_pre_open: bool
    ignore_open_auction: bool
    deactivate: bool
    seek_price_improvement: bool | None
    what_if_type: int | None
    sl_order_id: int | None
    sl_order_type: str | None
    pt_order_id: int | None
    pt_order_type: str | None
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class OrderAllocation:
    """How an advisor order is allocated to one account."""

    # BEGIN fields generated by scripts/gen_tws_models.py
    account: str | None = None
    position: float = 0.0
    position_desired: float = 0.0
    position_after: float = 0.0
    desired_alloc_qty: float = 0.0
    allowed_alloc_qty: float = 0.0
    is_monetary: bool = False
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class OrderState:
    """The margin, commission and status of an order as TWS sends it."""

    # BEGIN fields generated by scripts/gen_tws_models.py
    status: str | None = None
    init_margin_before: str | None = None
    maint_margin_before: str | None = None
    equity_with_loan_before: str | None = None
    init_margin_change: str | None = None
    maint_margin_change: str | None = None
    equity_with_loan_change: str | None = None
    init_margin_after: str | None = None
    maint_margin_after: str | None = None
    equity_with_loan_after: str | None = None
    commission: float | None = None
    min_commission: float | None = None
    max_commission: float | None = None
    commission_currency: str | None = None
    margin_currency: str | None = None
    init_margin_before_outside_rth: float | None = None
    maint_margin_before_outside_rth: float | None = None
    equity_with_loan_before_outside_rth: float | None = None
    init_margin_change_outside_rth: float | None = None
    maint_margin_change_outside_rth: float | None = None
    equity_with_loan_change_outside_rth: float | None = None
    init_margin_after_outside_rth: float | None = None
    maint_margin_after_outside_rth: float | None = None
    equity_with_loan_after_outside_rth: float | None = None
    suggested_size: float | None = None
    reject_reason: str | None = None
    order_allocations: tuple[OrderAllocation, ...] = ()
    warning_text: str | None = None
    completed_time: str | None = None
    completed_status: str | None = None
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class Execution:
    # BEGIN fields generated by scripts/gen_tws_models.py
    exec_id: str | None = None
    time: str | None = None
    """The server's time string, for example ``'20260102 10:00:00'``."""
    account: str | None = None
    """TWS's ``acctNumber``."""
    exchange: str | None = None
    side: Side | None = None
    shares: float = 0.0
    price: float = 0.0
    perm_id: int = 0
    client_id: int = 0
    order_id: int = 0
    liquidation: int = 0
    cum_qty: float = 0.0
    avg_price: float = 0.0
    order_ref: str | None = None
    ev_rule: str | None = None
    ev_multiplier: float = 0.0
    model_code: str | None = None
    last_liquidity: int = 0
    pending_price_revision: bool = False
    submitter: str | None = None
    opt_exercise_or_lapse_type: int = 0
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class CommissionReport:
    """The commission of one execution."""

    # BEGIN fields generated by scripts/gen_tws_models.py
    exec_id: str | None = None
    commission: float = 0.0
    currency: str | None = None
    realized_pnl: float | None = None
    yield_: float | None = None
    yield_redemption_date: int = 0
    # END fields generated by scripts/gen_tws_models.py


@dataclass(slots=True, frozen=True)
class Fill:
    """An execution and its commission report. ``commission_report`` is
    ``None`` until TWS sends it, right after the execution;
    ``realized_pnl`` is ``None`` until then too, and for a fill that opens
    a position."""

    contract: Contract
    execution: Execution
    commission_report: CommissionReport | None
    time: dt.datetime
    """When ibkit received the execution."""
    realized_pnl: float | None = None


@dataclass(slots=True, frozen=True)
class StatusUpdate:
    """The order's status changed."""

    status: TradeStatus


@dataclass(slots=True, frozen=True)
class FillUpdate:
    """The order (partly) filled."""

    fill: Fill


TradeUpdate = StatusUpdate | FillUpdate


@dataclass(slots=True, frozen=True)
class OrderBound:
    """TWS bound an order (for example one entered in TWS) to the API
    order id ``order_id`` of client ``client_id``."""

    perm_id: int
    client_id: int
    order_id: int


@dataclass(slots=True, frozen=True)
class CompletedOrder:
    """An order that is done, from ``client.orders.completed``."""

    contract: Contract
    order: Order
    status: TradeStatus
    completed_time: dt.datetime | None
    """``None`` when TWS sends no time or one in a form ibkit does not know."""
    completed_status: str
    """TWS's description of the end, for example ``'Filled Size: 100'``."""


@dataclass(slots=True, frozen=True)
class ExecutionFilter:
    """Which executions ``client.orders.executions`` returns; each ``None``
    matches all."""

    client_id: int | None = None
    account: str | None = None
    since: dt.datetime | None = None
    """Only executions after this time."""
    symbol: str | None = None
    sec_type: str | None = None
    """As TWS writes it, for example ``'STK'`` or ``'OPT'``."""
    exchange: str | None = None
    side: Side | None = None
    last_days: int | None = None
    """Only executions of the last this many days (server version 200 or newer)."""
    dates: tuple[dt.date, ...] = ()
    """Only executions on these days (server version 200 or newer)."""


@dataclass(slots=True, frozen=True)
class MarginImpact:
    """An account value now, the change that an order makes and the value
    after it."""

    before: float | None = None
    change: float | None = None
    after: float | None = None


@dataclass(slots=True, frozen=True)
class OrderPreview:
    """The margin and commission of an order that was not placed."""

    init_margin: MarginImpact = MarginImpact()
    maint_margin: MarginImpact = MarginImpact()
    equity_with_loan: MarginImpact = MarginImpact()
    margin_currency: str | None = None
    commission: float | None = None
    min_commission: float | None = None
    max_commission: float | None = None
    commission_currency: str | None = None
    warning: str | None = None
    """A warning TWS would show for the order, for example about its size."""


# ---- market data ---------------------------------------------------------------


@dataclass(slots=True, frozen=True)
class Greeks:
    """Option greeks as TWS computes them; ``None`` where TWS computed none."""

    implied_vol: float | None = None
    delta: float | None = None
    gamma: float | None = None
    vega: float | None = None
    theta: float | None = None
    option_price: float | None = None
    """The option price of the model."""
    underlying_price: float | None = None
    dividends_pv: float | None = None
    """The present value of the dividends before expiry."""


class Halt(_Choice):
    """Whether trading in the contract is halted."""

    NOT_HALTED = 'notHalted'
    GENERAL = 'general'
    """Halted for a regulatory reason."""
    VOLATILITY = 'volatility'
    """Halted for volatility."""


@dataclass(slots=True, frozen=True)
class Efp:
    """An exchange for physical computation of a single stock future or an
    index future."""

    basis_points: float | None = None
    """The annualized basis points of the financing rate."""
    formatted_basis_points: str | None = None
    """``basis_points`` as TWS shows it."""
    implied_future: float | None = None
    """The implied future price."""
    hold_days: int | None = None
    """The days until the future's last trade date."""
    future_last_trade_date: str | None = None
    dividend_impact: float | None = None
    """The dividends expected until the future's last trade date."""
    dividends_to_last_trade_date: float | None = None


@dataclass(slots=True, frozen=True)
class RtTrade:
    """A trade of the time and sales feed (``GenericTick.RT_VOLUME``)."""

    price: float | None = None
    size: float | None = None
    time: dt.datetime | None = None
    total_volume: float | None = None
    """The volume of the day so far."""
    vwap: float | None = None
    """The volume-weighted average price of the day."""
    single_market_maker: bool = False
    """The trade was filled by one market maker."""


@dataclass(slots=True, frozen=True)
class Dividends:
    """IB's dividend data (``GenericTick.IB_DIVIDENDS``)."""

    past_12_months: float | None = None
    """The dividends of the past 12 months."""
    next_12_months: float | None = None
    """The dividends expected in the next 12 months."""
    next_date: dt.date | None = None
    next_amount: float | None = None


@dataclass(slots=True, frozen=True)
class Quote:
    """Top-of-book market data of one contract. Many fields need a
    ``GenericTick`` (see ``market.stream``); their docs name it. Delayed
    data fills the same fields, and ``data`` tells which data it is."""

    contract: Contract = Contract()
    time: dt.datetime | None = None
    """When the quote last changed."""
    data: MarketData = MarketData.LIVE
    """The market data type of the values, as TWS reports it."""
    bid: float | None = None
    bid_size: float | None = None
    ask: float | None = None
    ask_size: float | None = None
    last: float | None = None
    last_size: float | None = None
    volume: float | None = None
    open: float | None = None
    high: float | None = None
    low: float | None = None
    close: float | None = None
    """The previous session's close."""
    bid_exchange: str | None = None
    """The exchanges with the bid, the ask and the last trade, as letters that
    [``Contracts::smart_components``](super::Contracts::smart_components) of
    ``bbo_exchange`` explains."""
    ask_exchange: str | None = None
    last_exchange: str | None = None
    last_time: dt.datetime | None = None
    """The time of the last trade."""
    last_regulatory_time: dt.datetime | None = None
    """The time of the last trade, with a regulatory snapshot."""
    halted: Halt | None = None
    """``None`` when TWS does not know (it sends -1, usually with frozen data)."""
    bid_yield: float | None = None
    """The implied yields of a bond at the bid, the ask and the last price."""
    ask_yield: float | None = None
    last_yield: float | None = None
    greeks: Greeks | None = None
    """The greeks of TWS's option model, for an option. These are the greeks to
    hedge and measure risk with; the bid, ask and last computations differ
    from them only in the volatility implied by that price, so only their
    implied volatility is kept."""
    bid_implied_vol: float | None = None
    ask_implied_vol: float | None = None
    last_implied_vol: float | None = None
    custom_greeks: Greeks | None = None
    """The greeks at a price that the user set in TWS."""
    bid_efp: Efp | None = None
    """The exchange for physical computations, for a single stock future or an
    index future: at the bid, ask, last, open, high, low and close."""
    ask_efp: Efp | None = None
    last_efp: Efp | None = None
    open_efp: Efp | None = None
    high_efp: Efp | None = None
    low_efp: Efp | None = None
    close_efp: Efp | None = None
    min_tick: float | None = None
    """The smallest price change of the market data (it can differ from the
    order tick size of the contract details)."""
    bbo_exchange: str | None = None
    """The exchange code for
    [``Contracts::smart_components``](super::Contracts::smart_components)."""
    snapshot_permissions: int | None = None
    """TWS's snapshot permissions bitmask for the contract."""
    call_volume: float | None = None
    """``GenericTick.OPTION_VOLUME``."""
    put_volume: float | None = None
    call_open_interest: float | None = None
    """``GenericTick.OPTION_OPEN_INTEREST`` (also the open interest of HSI
    futures)."""
    put_open_interest: float | None = None
    historical_vol: float | None = None
    """``GenericTick.HISTORICAL_VOLATILITY``: the 30-day historical volatility."""
    average_option_volume: float | None = None
    """``GenericTick.AVERAGE_OPTION_VOLUME``: the average volume of the
    options."""
    implied_vol: float | None = None
    """``GenericTick.OPTION_IMPLIED_VOLATILITY``: the 30-day implied volatility
    of the options on the contract."""
    index_future_premium: float | None = None
    """``GenericTick.INDEX_FUTURE_PREMIUM``: the points the index future is
    over the index."""
    low_13_week: float | None = None
    """``GenericTick.MISCELLANEOUS_STATS``: the lows and highs of 13, 26 and 52
    weeks and the average daily volume of 90 days."""
    high_13_week: float | None = None
    low_26_week: float | None = None
    high_26_week: float | None = None
    low_52_week: float | None = None
    high_52_week: float | None = None
    average_volume: float | None = None
    mark_price: float | None = None
    """``GenericTick.MARK_PRICE``: the theoretical value that TWS uses for P&L."""
    creditman_mark_price: float | None = None
    """``GenericTick.CREDITMAN_MARK_PRICE`` (IB: not currently available)."""
    creditman_slow_mark_price: float | None = None
    """``GenericTick.CREDITMAN_SLOW_MARK_PRICE``: the mark price of TWS's
    portfolio window."""
    auction_volume: float | None = None
    """``GenericTick.AUCTION_VALUES``: the shares, the price and the imbalance
    of the next auction if it were held now, and the regulatory imbalance."""
    auction_price: float | None = None
    auction_imbalance: float | None = None
    regulatory_imbalance: float | None = None
    rt_volume: RtTrade | None = None
    """``GenericTick.RT_VOLUME``: the last trade of time and sales, with odd
    lots and unreportable trades."""
    rt_trade_volume: RtTrade | None = None
    """``GenericTick.RT_TRADE_VOLUME``: the last trade of time and sales,
    without unreportable trades."""
    shortable: float | None = None
    """``GenericTick.SHORTABLE``: above 2.5 at least 1000 shares can be
    borrowed, above 1.5 shares can be located, 1.5 or less none."""
    shortable_shares: float | None = None
    """``GenericTick.SHORTABLE``: the shares that can be sold short."""
    fundamental_ratios: dict[str, float] | None = None
    """``GenericTick.FUNDAMENTAL_RATIOS``: IB's fundamental ratios
    (``PEEXCLXOR``, ...); ratios that IB does not have are left out."""
    trade_count: float | None = None
    """``GenericTick.TRADE_COUNT``: trades today."""
    trade_rate: float | None = None
    """``GenericTick.TRADE_RATE``: trades per minute."""
    volume_rate: float | None = None
    """``GenericTick.VOLUME_RATE``: shares per minute."""
    last_rth_trade: float | None = None
    """``GenericTick.LAST_RTH_TRADE``: the last price of regular trading hours."""
    rt_historical_vol: float | None = None
    """``GenericTick.RT_HISTORICAL_VOLATILITY``: the 30-day real-time
    historical volatility."""
    dividends: Dividends | None = None
    """``GenericTick.IB_DIVIDENDS``."""
    bond_factor_multiplier: float | None = None
    """``GenericTick.BOND_FACTOR_MULTIPLIER``: the current principal of a bond
    over its original principal."""
    short_term_volume_3_min: float | None = None
    """``GenericTick.SHORT_TERM_VOLUME``: the volume of the last 3, 5 and 10
    minutes."""
    short_term_volume_5_min: float | None = None
    short_term_volume_10_min: float | None = None
    futures_open_interest: float | None = None
    """``GenericTick.FUTURES_OPEN_INTEREST``."""
    etf_nav_close: float | None = None
    """``GenericTick.ETF_NAV_CLOSE``: the ETF's net asset value at today's and
    the previous close."""
    etf_nav_prior_close: float | None = None
    etf_nav_bid: float | None = None
    """``GenericTick.ETF_NAV_BID_ASK``."""
    etf_nav_ask: float | None = None
    etf_nav_last: float | None = None
    """``GenericTick.ETF_NAV_LAST``."""
    etf_frozen_nav_last: float | None = None
    """``GenericTick.ETF_FROZEN_NAV_LAST``: the last net asset value, with
    frozen data."""
    etf_nav_high: float | None = None
    """``GenericTick.ETF_NAV_HIGH_LOW``."""
    etf_nav_low: float | None = None
    estimated_ipo_midpoint: float | None = None
    """``GenericTick.IPO_PRICES``: the midpoint of the IPO price range, and the
    final IPO price."""
    final_ipo_last: float | None = None
    odd_lot_bid: float | None = None
    """``GenericTick.ODD_LOT``: the odd-lot quote (server version 225 or
    newer)."""
    odd_lot_ask: float | None = None
    odd_lot_bid_size: float | None = None
    odd_lot_ask_size: float | None = None
    odd_lot_bid_exchange: str | None = None
    odd_lot_ask_exchange: str | None = None
    reuters_mutual_funds: str | None = None
    """Reuters mutual fund data, as TWS sends it."""
    social_market_analytics: str | None = None
    """Social market analytics data, as TWS sends it."""

    @property
    def mid(self) -> float | None:
        """The midpoint of bid and ask, when both are there."""
        if self.bid is None or self.ask is None:
            return None
        return (self.bid + self.ask) / 2


@tagged('last')
@dataclass(slots=True, frozen=True)
class LastTick:
    """A trade."""

    time: dt.datetime
    price: float
    size: float
    exchange: str
    special_conditions: str
    past_limit: bool
    """The price is outside the limit price band."""
    unreported: bool
    """The trade is not reported to the tape."""


@tagged('bidAsk')
@dataclass(slots=True, frozen=True)
class BidAskTick:
    time: dt.datetime
    bid: float
    ask: float
    bid_size: float
    ask_size: float
    bid_past_low: bool
    ask_past_high: bool


@tagged('midPoint')
@dataclass(slots=True, frozen=True)
class MidPointTick:
    time: dt.datetime
    price: float


Tick = LastTick | BidAskTick | MidPointTick


@dataclass(slots=True, frozen=True)
class DepthLevel:
    price: float
    size: float
    market_maker: str | None = None
    """The market maker of a level 2 book (not SMART depth)."""
    exchange: str | None = None
    """The exchange of a SMART depth level."""


@dataclass(slots=True, frozen=True)
class OrderBook:
    """Bids and asks, best first."""

    bids: tuple[DepthLevel, ...] = ()
    asks: tuple[DepthLevel, ...] = ()


@dataclass(slots=True, frozen=True)
class DepthExchange:
    exchange: str
    sec_type: str
    listing_exchange: str | None
    service_data_type: str
    """``'Deep'`` (price levels) or ``'Deep2'`` (with market makers)."""
    agg_group: int | None


# ---- history -------------------------------------------------------------------


@dataclass(slots=True, frozen=True)
class Period:
    """How far back a request reaches: ``Period.days(5)``."""

    count: int
    unit: PeriodUnit

    @classmethod
    def seconds(cls, count: int) -> Period:
        return cls(count, PeriodUnit.SECONDS)

    @classmethod
    def days(cls, count: int) -> Period:
        return cls(count, PeriodUnit.DAYS)

    @classmethod
    def weeks(cls, count: int) -> Period:
        return cls(count, PeriodUnit.WEEKS)

    @classmethod
    def months(cls, count: int) -> Period:
        return cls(count, PeriodUnit.MONTHS)

    @classmethod
    def years(cls, count: int) -> Period:
        return cls(count, PeriodUnit.YEARS)


@dataclass(slots=True, frozen=True)
class Bar:
    """One bar. Daily and longer bars start at midnight UTC of their trading
    date, so ``time.date()`` is that date."""

    time: dt.datetime
    open: float
    high: float
    low: float
    close: float
    volume: float | None = None
    wap: float | None = None
    """The volume-weighted average price."""
    count: int | None = None
    """The number of trades."""


@dataclass(slots=True, frozen=True)
class Session:
    date: dt.date
    """The trading date that the session belongs to."""
    start: dt.datetime
    end: dt.datetime


@dataclass(slots=True, frozen=True)
class Schedule:
    time_zone: str
    """The exchange's time zone, such as ``'US/Eastern'``."""
    sessions: tuple[Session, ...]


@dataclass(slots=True, frozen=True)
class HistogramData:
    """``count`` trades at ``price``."""

    price: float
    count: float


# ---- account -------------------------------------------------------------------


@dataclass(slots=True, frozen=True)
class AccountValue:
    account: str
    tag: str
    """The TWS key, such as ``'NetLiquidation'`` or ``'CashBalance'``."""
    value: str
    """As TWS sends it (a number for most tags; text for ``AccountType``)."""
    amount: float | None
    """``value`` as a number, when it is one."""
    currency: str | None
    model_code: str | None


@dataclass(slots=True, frozen=True)
class PortfolioItem:
    account: str
    contract: Contract
    quantity: float
    market_price: float | None
    market_value: float | None
    average_cost: float | None
    unrealized_pnl: float | None
    realized_pnl: float | None


@tagged('value')
@dataclass(slots=True, frozen=True)
class ValueUpdate:
    """An account value changed."""

    value: AccountValue


@tagged('portfolio')
@dataclass(slots=True, frozen=True)
class PortfolioUpdate:
    """A position of the portfolio changed."""

    item: PortfolioItem


@tagged('time')
@dataclass(slots=True, frozen=True)
class TimeUpdate:
    """The time of the account's last update, in the time zone of TWS."""

    time: dt.time


AccountUpdate = ValueUpdate | PortfolioUpdate | TimeUpdate


@dataclass(slots=True, frozen=True)
class AccountSnapshot:
    values: tuple[AccountValue, ...]
    portfolio: tuple[PortfolioItem, ...]


@dataclass(slots=True, frozen=True)
class Position:
    account: str
    model_code: str | None
    contract: Contract
    quantity: float
    avg_cost: float


@dataclass(slots=True, frozen=True)
class Pnl:
    """Profit and loss of an account or a position; ``None`` where TWS has
    computed none. ``position`` and ``value`` are for a position only."""

    daily_pnl: float | None = None
    unrealized_pnl: float | None = None
    realized_pnl: float | None = None
    position: float | None = None
    value: float | None = None


@dataclass(slots=True, frozen=True)
class FamilyCode:
    account_id: str = field(default='', metadata={'wire': 'accountID'})
    family_code: str = field(default='', metadata={'wire': 'familyCodeStr'})


# ---- connection ----------------------------------------------------------------


@dataclass(slots=True, frozen=True)
class UserInfo:
    white_branding_id: str | None
    """``None`` for an IB login."""


@dataclass(slots=True, frozen=True)
class VerifyChallenge:
    """What TWS asks a registered API vendor to sign."""

    api_data: str
    xyz_challenge: str | None
    """Only in the exchange with an opaque ISV key."""


@dataclass(slots=True, frozen=True)
class VerifyAnswer:
    api_data: str
    xyz_response: str | None = None
    """The answer to ``xyz_challenge``; needed only with an opaque ISV key."""


@dataclass(slots=True, frozen=True)
class Verify:
    """Verify this application as a registered IB API vendor while
    connecting: ``sign`` answers TWS's challenge, and ``connect`` fails when
    TWS refuses the answer. With ``opaque_isv_key`` the challenge has an
    ``xyz_challenge`` that the answer must answer too."""

    api_name: str
    api_version: str
    sign: Callable[[VerifyChallenge], VerifyAnswer]
    opaque_isv_key: str | None = None


# ---- TWS settings --------------------------------------------------------------


@dataclass(slots=True, frozen=True)
class LockAndExitConfig:
    auto_logoff_time: str | None = None
    auto_logoff_period: str | None = None
    auto_logoff_type: str | None = None


@dataclass(slots=True, frozen=True)
class MessageConfig:
    """A TWS confirmation message and whether it shows."""

    id: int | None = None
    title: str | None = None
    message: str | None = None
    default_action: str | None = None
    enabled: bool | None = None


@dataclass(slots=True, frozen=True)
class ApiPrecautions:
    """Global Configuration > API > Precautions."""

    bypass_order_precautions: bool | None = None
    bypass_bond_warning: bool | None = None
    bypass_negative_yield_confirmation: bool | None = None
    bypass_called_bond_warning: bool | None = None
    bypass_same_action_pair_trade_warning: bool | None = None
    bypass_flagged_accounts_warning: bool | None = None
    bypass_price_based_volatility_warning: bool | None = None
    bypass_redirect_order_warning: bool | None = None
    bypass_no_overfill_protection: bool | None = None
    bypass_route_marketable_to_bbo: bool | None = field(
        default=None, metadata={'wire': 'bypassRouteMarketableToBBO'}
    )


@dataclass(slots=True, frozen=True)
class ApiSettings:
    """Global Configuration > API > Settings."""

    read_only_api: bool | None = None
    total_quantity_for_mutual_funds: bool | None = None
    download_open_orders_on_connection: bool | None = None
    include_virtual_fx_positions: bool | None = None
    prepare_daily_pnl: bool | None = field(
        default=None, metadata={'wire': 'prepareDailyPnL'}
    )
    send_status_updates_for_volatility_orders: bool | None = None
    encode_api_messages: str | None = None
    socket_port: int | None = None
    use_negative_auto_range: bool | None = None
    create_api_message_log_file: bool | None = None
    include_market_data_in_log_file: bool | None = None
    expose_trading_schedule_to_api: bool | None = None
    split_insured_deposit_from_cash_balance: bool | None = None
    send_zero_positions_for_today_only: bool | None = None
    let_api_account_requests_switch_subscription: bool | None = None
    use_account_groups_with_allocation_methods: bool | None = None
    logging_level: str | None = None
    master_client_id: int | None = None
    bulk_data_timeout: int | None = None
    component_exch_separator: str | None = None
    show_forex_data_in_tenth_pips: bool | None = field(
        default=None, metadata={'wire': 'showForexDataIn1_10Pips'}
    )
    allow_forex_trading_in_tenth_pips: bool | None = field(
        default=None, metadata={'wire': 'allowForexTradingIn1_10Pips'}
    )
    round_account_values_to_nearest_whole_number: bool | None = None
    send_market_data_in_lots_for_us_stocks: bool | None = None
    show_advanced_order_reject_in_ui: bool | None = None
    reject_messages_above_max_rate: bool | None = None
    maintain_connection_on_incorrect_fields: bool | None = None
    compatibility_mode_nasdaq_stocks: bool | None = None
    send_instrument_timezone: str | None = None
    send_forex_data_in_compatibility_mode: bool | None = None
    maintain_and_resubmit_orders_on_reconnect: bool | None = None
    historical_data_max_size: int | None = None
    auto_report_netting_event_contract_trades: bool | None = None
    option_exercise_request_type: str | None = None
    allow_localhost_only: bool | None = None
    trusted_ips: tuple[str, ...] = field(default=(), metadata={'wire': 'trustedIPs'})


@dataclass(slots=True, frozen=True)
class ApiConfig:
    precautions: ApiPrecautions | None = None
    settings: ApiSettings | None = None


@dataclass(slots=True, frozen=True)
class SmartRoutingConfig:
    seek_price_improvement: bool | None = None
    pre_open_reroute: bool | None = None
    do_not_route_to_dark_pools: bool | None = None
    default_algorithm: str | None = None


@dataclass(slots=True, frozen=True)
class OrdersConfig:
    smart_routing: SmartRoutingConfig | None = None


@dataclass(slots=True, frozen=True)
class TwsConfig:
    """The TWS settings that the API can read and change; ``None`` where
    TWS sent no value. TWS does not document its text settings, so they are
    strings as TWS sends them."""

    lock_and_exit: LockAndExitConfig | None = None
    messages: tuple[MessageConfig, ...] = ()
    api: ApiConfig | None = None
    orders: OrdersConfig | None = None


@dataclass(slots=True, frozen=True)
class ConfigWarning:
    """A warning about a change; TWS applies the change only when the next
    update accepts it."""

    message_id: int | None = None
    title: str | None = None
    message: str | None = None


@dataclass(slots=True, frozen=True)
class ConfigUpdate:
    """A change of the TWS settings: ``None`` keeps a setting. Accept the
    warnings of an earlier attempt in ``accepted_warnings``."""

    lock_and_exit: LockAndExitConfig | None = None
    messages: tuple[MessageConfig, ...] = ()
    api: ApiConfig | None = None
    orders: OrdersConfig | None = None
    accepted_warnings: tuple[ConfigWarning, ...] = ()
    reset_api_order_sequence: bool | None = field(
        default=None, metadata={'wire': 'resetAPIOrderSequence'}
    )


@dataclass(slots=True, frozen=True)
class ConfigUpdateResult:
    """TWS's answer to a ``ConfigUpdate``. TWS can refuse a change without a
    TWS error: read ``errors`` and ``warnings``."""

    status: str | None = None
    message: str | None = None
    changed_fields: tuple[str, ...] = ()
    errors: tuple[str, ...] = ()
    warnings: tuple[ConfigWarning, ...] = ()
    """Accept these in a new update to apply the change."""


# ---- scanner, news, WSH, display groups ----------------------------------------


@dataclass(slots=True, frozen=True)
class ScannerSubscription:
    """What to scan. ``instrument``, ``location`` and ``scan_code`` take the
    codes that ``scanner.parameters`` lists, for example
    ``ScannerSubscription('STK', 'STK.US.MAJOR', 'TOP_PERC_GAIN', rows=10)``.
    An unset filter does not filter."""

    instrument: str
    location: str
    scan_code: str
    rows: int | None = None
    """TWS sends at most 50."""
    price_above: float | None = None
    price_below: float | None = None
    volume_above: int | None = None
    market_cap_above: float | None = None
    market_cap_below: float | None = None
    average_option_volume_above: int | None = None
    moody_rating_above: str | None = None
    """Bond ratings, such as ``'AAA'``."""
    moody_rating_below: str | None = None
    sp_rating_above: str | None = None
    sp_rating_below: str | None = None
    maturity_date_above: str | None = None
    """Bond maturity dates as TWS takes them (``'yyyymmdd'``)."""
    maturity_date_below: str | None = None
    coupon_rate_above: float | None = None
    coupon_rate_below: float | None = None
    exclude_convertible: bool = False
    """Leave out convertible bonds."""
    scanner_setting_pairs: str | None = None
    """TWS's scanner setting pairs, such as ``'Annual,true'``."""
    stock_type_filter: str | None = None
    """``'ALL'``, ``'STOCK'`` or ``'ETF'``."""
    filters: tuple[TagValue, ...] = ()
    """More filters by the codes that ``scanner.parameters`` lists, such as
    ``TagValue('changePercAbove', '5')``."""
    options: tuple[TagValue, ...] = ()
    """TWS's ``scannerSubscriptionOptions`` (IB: "for internal use")."""


@dataclass(slots=True, frozen=True)
class ScanResult:
    rank: int
    """The position in the result set, from 0."""
    contract_details: ContractDetails
    """The contract with its market name; the scanner sends no other details."""
    distance: str | None
    benchmark: str | None
    projection: str | None
    legs: str | None


@dataclass(slots=True, frozen=True)
class NewsProvider:
    code: str
    name: str


@tagged('text')
@dataclass(slots=True, frozen=True)
class TextArticle:
    """Plain text or HTML."""

    text: str


@tagged('binary')
@dataclass(slots=True, frozen=True)
class BinaryArticle:
    """A binary document, usually a PDF, base64-encoded."""

    base64: str


NewsArticle = TextArticle | BinaryArticle


@dataclass(slots=True, frozen=True)
class NewsHeadline:
    time: dt.datetime
    provider: str
    article_id: str
    """Read the article with ``news.article(provider, article_id)``."""
    headline: str
    extra_data: str | None = None
    """More data about the article that a live headline (``news.ticks``)
    can carry, as TWS sends it; ``None`` for historical headlines."""


@dataclass(slots=True, frozen=True)
class Bulletin:
    id: int
    kind: BulletinKind
    message: str
    exchange: str
    """The exchange the bulletin is about."""


@tagged('contract')
@dataclass(slots=True, frozen=True)
class WshContractEvents:
    """The events of one contract."""

    con_id: int


@tagged('filter')
@dataclass(slots=True, frozen=True)
class WshFilterEvents:
    """The events that a WSH filter selects, such as
    ``{'watchlist': ['8314']}``; ``wsh.meta()`` describes the filters."""

    json: Any


@dataclass(slots=True, frozen=True)
class WshFilter:
    """Which WSH events ``wsh.events`` returns: build it with
    ``WshFilter.contract(con_id)`` or ``WshFilter.filter(json)``."""

    events: WshContractEvents | WshFilterEvents
    fill_watchlist: bool = False
    """Add the events of the contracts on the TWS watchlists."""
    fill_portfolio: bool = False
    """Add the events of the contracts in the portfolio."""
    fill_competitors: bool = False
    """Add the events of the competitors of the contracts."""
    start: dt.date | None = None
    end: dt.date | None = None
    limit: int | None = None

    @classmethod
    def contract(
        cls,
        con_id: int,
        *,
        fill_watchlist: bool = False,
        fill_portfolio: bool = False,
        fill_competitors: bool = False,
        start: dt.date | None = None,
        end: dt.date | None = None,
        limit: int | None = None,
    ) -> WshFilter:
        return cls(
            WshContractEvents(con_id),
            fill_watchlist,
            fill_portfolio,
            fill_competitors,
            start,
            end,
            limit,
        )

    @classmethod
    def filter(
        cls,
        json: Any,
        *,
        fill_watchlist: bool = False,
        fill_portfolio: bool = False,
        fill_competitors: bool = False,
        start: dt.date | None = None,
        end: dt.date | None = None,
        limit: int | None = None,
    ) -> WshFilter:
        return cls(
            WshFilterEvents(json),
            fill_watchlist,
            fill_portfolio,
            fill_competitors,
            start,
            end,
            limit,
        )


@tagged('empty')
@dataclass(slots=True, frozen=True)
class DisplayEmpty:
    """The display group has no contract selected."""


@tagged('contract')
@dataclass(slots=True, frozen=True)
class DisplayContract:
    """The display group shows contract ``con_id`` at ``exchange``."""

    con_id: int
    exchange: str = 'SMART'


@tagged('combo')
@dataclass(slots=True, frozen=True)
class DisplayCombo:
    """The display group shows a combo; TWS does not say which."""


DisplayGroupContract = DisplayEmpty | DisplayContract | DisplayCombo


# ---- wire conversion ---------------------------------------------------------


#: The wire name of a field that holds the fields the class does not list.
FLATTEN = '*'

#: The fields of the TWS wire models (the classes of this module, by name)
#: whose Python name is not the snake_case of the wire name: Python name ->
#: wire name. The converter and scripts/gen_tws_models.py read this one
#: table; every other field is the snake_case of its wire name.
FRIENDLY_NAMES: dict[str, dict[str, str]] = {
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


@functools.cache
def _layout(cls: type) -> tuple[tuple[str, str, Any, bool], ...]:
    """(field name, wire name, type, TWS action) of each field of data
    class ``cls``; the wire name is ``FLATTEN`` for a field that holds the
    fields the class does not list."""
    hints = typing.get_type_hints(cls)
    renames = FRIENDLY_NAMES.get(cls.__name__, {}) if cls.__module__ == __name__ else {}
    out: list[tuple[str, str, Any, bool]] = []
    for f in dataclasses.fields(cls):
        head, *rest = f.name.split('_')
        camel = head + ''.join(p.title() for p in rest)
        wire_name: str = renames.get(f.name) or f.metadata.get('wire', camel)
        if f.metadata.get('flatten', False):
            wire_name = FLATTEN
        # The side goes to TWS as its action (BUY, SELL, SSHORT).
        action = renames.get(f.name) == 'action'
        out.append((f.name, wire_name, hints[f.name], action))
    return tuple(out)


def _shape(hint: Any, value: Any, ok: bool) -> None:
    """Raise ``ValueError`` when ``value`` does not have the JSON form of
    ``hint``, so that an untagged union tries its next type."""
    if not ok:
        raise ValueError(f'{value!r:.60} is not the JSON form of {hint}')


def decode(hint: Any, value: Any, tws: bool = True) -> Any:
    """``value`` (the serde form) as a value of type ``hint``. With ``tws``,
    TWS's "not set" values (an empty text, NaN, ``UNSET_DOUBLE`` and
    ``UNSET_INTEGER``) of an optional field are ``None``; the Web API passes
    ``tws=False`` and keeps IBKR's values."""
    args: tuple[Any, ...] = typing.get_args(hint)
    if typing.get_origin(hint) in (types.UnionType, typing.Union):
        absent = value is None or (
            tws
            and (
                value == ''
                or (
                    isinstance(value, float)
                    and (math.isnan(value) or value == UNSET_DOUBLE)
                )
                or (type(value) is int and value == UNSET_INTEGER)
            )
        )
        if type(None) in args and absent:
            return None
        variants = {_TAGS[a]: a for a in args if a in _TAGS}
        if variants and isinstance(value, Mapping):
            fields = typing.cast(Mapping[str, object], value)
            key = next(iter(variants))[0]
            return from_wire(variants[(key, str(fields[key]))], fields, tws)
        for arg in args:
            if arg is not type(None):
                try:
                    return decode(arg, value, tws)
                # A struct that lacks a required field raises TypeError.
                except (ValueError, TypeError):
                    continue
        return value
    if typing.get_origin(hint) in (tuple, list):
        _shape(hint, value, isinstance(value, list | tuple))
        items = [decode(args[0], v, tws) for v in typing.cast(list[Any], value)]
        return tuple(items) if typing.get_origin(hint) is tuple else items
    if typing.get_origin(hint) is dict:
        _shape(hint, value, isinstance(value, Mapping))
        entries = typing.cast(Mapping[str, Any], value).items()
        return {k: decode(args[1], v, tws) for k, v in entries}
    if hint in (str, int, float, bool):
        _shape(hint, value, not isinstance(value, Mapping | list))
    if hint is dt.datetime:
        if isinstance(value, str):
            return dt.datetime.fromisoformat(value)
        return dt.datetime.fromtimestamp(value, dt.UTC)
    if hint is dt.date:
        return dt.date.fromisoformat(value)
    if hint is dt.time:
        return dt.time.fromisoformat(value)
    if isinstance(hint, type) and issubclass(hint, Enum):
        return hint(value)
    if dataclasses.is_dataclass(hint):
        _shape(hint, value, isinstance(value, Mapping))
        return from_wire(typing.cast(type[Any], hint), value, tws)
    return value


def from_wire(cls: type[T], wire: Mapping[str, object], tws: bool = True) -> T:
    """``cls`` built from the camelCase serde form of its Rust type; see
    ``decode`` for ``tws``."""
    layout = _layout(cls)
    fields = {
        name: decode(hint, wire[key], tws)
        for name, key, hint, _ in layout
        if key in wire
    }
    for name, key, _, _ in layout:
        if key == FLATTEN:
            known = {k for _, k, _, _ in layout}
            fields[name] = {k: v for k, v in wire.items() if k not in known}
    return cls(**fields)


def wire(value: object) -> Any:
    """The camelCase serde form of ``value``. Unset (``None``) fields are
    left out, so the Rust side fills its defaults."""
    if isinstance(value, Enum):
        return value.value
    if isinstance(value, dt.datetime):
        if value.tzinfo is None:
            raise InvalidArgumentError(
                f'the time {value} has no time zone, so ibkit cannot know which '
                'moment it is; pass an aware datetime, for example '
                'datetime(2026, 1, 2, 15, 0, tzinfo=datetime.UTC)'
            )
        return value.astimezone(dt.UTC).isoformat()
    if isinstance(value, dt.date):
        return value.isoformat()
    if isinstance(value, Period):
        return {value.unit.value: value.count}
    if isinstance(value, (tuple, list)):
        return [wire(v) for v in typing.cast(list[object], value)]
    if isinstance(value, Mapping):
        items = typing.cast(Mapping[str, object], value).items()
        return {k: wire(v) for k, v in items}
    if dataclasses.is_dataclass(value) and not isinstance(value, type):
        out: dict[str, Any] = {}
        if type(value) in _TAGS:
            key, tag = _TAGS[type(value)]
            out[key] = tag
        # A frozen slotted data class gives its field values in field order.
        values: list[object] = typing.cast(list[object], value.__getstate__())
        for (_, key, _, action), v in zip(_layout(type(value)), values, strict=True):
            if v is None:
                continue
            if key == FLATTEN:
                out.update(wire(v))
            else:
                out[key] = _TWS_ACTIONS[Side(v)] if action else wire(v)
        return out
    return value


def fill_from_wire(wire: FillWire) -> Fill:
    report = wire['commissionReport']
    return Fill(
        contract=from_wire(Contract, wire['contract']),
        execution=from_wire(Execution, wire['execution']),
        # The commission report has no execId until TWS has sent it.
        commission_report=from_wire(CommissionReport, report)
        if report['execId']
        else None,
        time=dt.datetime.fromtimestamp(wire['time'], dt.UTC),
        realized_pnl=wire['realizedPnl'],
    )


def update_from_wire(wire: TradeUpdateWire) -> TradeUpdate:
    if wire['type'] == 'fill':
        return FillUpdate(fill_from_wire(wire['fill']))
    return StatusUpdate(TradeStatus(wire['status']))
