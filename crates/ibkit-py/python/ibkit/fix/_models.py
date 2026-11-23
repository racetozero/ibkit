"""Data of the FIX API: the TWS contract and order with IB's FIX order
types and features, and what IB sends. The classes convert with the same
functions as ``ibkit.models``; the FIX order builders run in the Rust core
(``ibkit_fix::IbOrder``), so there is one mapping from orders to FIX tags.
"""

from __future__ import annotations

import datetime as dt
from dataclasses import dataclass, field
from typing import ClassVar, Literal

from .. import _ibkit
from .. import models as tws
from ..errors import InvalidArgumentError
from ..models import (
    AdjustableStop,
    AdjustedStop,
    AdjustedStopLimit,
    AdjustedTrail,
    AdjustedTrailLimit,
    ConditionAction,
    ExecutionCondition,
    MarginCondition,
    OcaType,
    OrderCondition,
    PercentChangeCondition,
    PriceCondition,
    Side,
    SideLike,
    TagValue,
    TimeCondition,
    TradeStatus,
    Trail,
    VolumeCondition,
    _Choice,
    from_wire,
    wire,
)

__all__ = [
    'AdaptivePriority',
    'AdjustableStop',
    'AdjustedStop',
    'AdjustedStopLimit',
    'AdjustedTrail',
    'AdjustedTrailLimit',
    'Algo',
    'AlgoType',
    'AlgoWindow',
    'AllocStatus',
    'Allocation',
    'AllocationAck',
    'AuctionStrategy',
    'Bulletin',
    'Capacity',
    'ConditionAction',
    'Contract',
    'Decider',
    'ExecutionCondition',
    'ExecutionReport',
    'ExemptReason',
    'ExerciseType',
    'Extras',
    'Facilitation',
    'Fill',
    'Hedge',
    'Hkidr',
    'Leg',
    'MarginCondition',
    'Message',
    'Mifir',
    'OcaType',
    'OnBehalfOf',
    'Order',
    'OrderCondition',
    'PegBest',
    'PegChange',
    'PegToBenchmark',
    'PegToStock',
    'PercentChangeCondition',
    'PriceCondition',
    'RiskAversion',
    'ShortSale',
    'ShortSaleType',
    'SmartStrategy',
    'TimeCondition',
    'Tls',
    'TradeUpdate',
    'Trail',
    'TriggerMethod',
    'UpdateType',
    'Urgency',
    'Volatility',
    'VolatilityPeriod',
    'VolatilityReference',
    'VolumeCondition',
    'WhatIf',
]


# ---- enums -----------------------------------------------------------------------


class RiskAversion(_Choice):
    AGGRESSIVE = 'aggressive'
    PASSIVE = 'passive'
    NEUTRAL = 'neutral'
    GET_DONE = 'getDone'


class AdaptivePriority(_Choice):
    URGENT = 'urgent'
    NORMAL = 'normal'
    PATIENT = 'patient'


class AuctionStrategy(_Choice):
    """BOX price improvement auction strategy (6173)."""

    MATCH = 'match'
    IMPROVE = 'improve'
    TRANSPARENT = 'transparent'


class TriggerMethod(_Choice):
    """Stop trigger method (6115)."""

    DOUBLE_BID_ASK = 'doubleBidAsk'
    LAST = 'last'
    DOUBLE_LAST = 'doubleLast'
    BID_ASK = 'bidAsk'
    LAST_OR_BID_ASK = 'lastOrBidAsk'


class SmartStrategy(_Choice):
    """SmartStrategy (6559)."""

    HIGHEST_REBATE = 'highestRebate'
    PRIMARY_EXCHANGE = 'primaryExchange'
    HIGHEST_VOLUME_WITH_REBATE = 'highestVolumeWithRebate'
    HIGHEST_VOLUME_LOWEST_FEE = 'highestVolumeLowestFee'


class Capacity(_Choice):
    """OptionAcct (6122): who the order is for."""

    CUSTOMER = 'customer'
    FIRM = 'firm'
    MARKET_MAKER = 'marketMaker'
    BROKER_DEALER = 'brokerDealer'
    AWAY_MARKET_MAKER = 'awayMarketMaker'
    SPECIALIST_IN_UNDERLYING = 'specialistInUnderlying'
    JOINT_BACK_OFFICE = 'jointBackOffice'


class ExemptReason(_Choice):
    """ShortSaleExemptionReason (1688, 1689). IB rejects ``ABOVE_NBB``,
    accepts ``ODD_LOT`` only below one round lot, and
    ``RISKLESS_PRINCIPAL`` and ``VWAP`` only on done-away orders."""

    UNKNOWN = 'unknown'
    INCOMING_SHORT_SALE_EXEMPT = 'incomingShortSaleExempt'
    ABOVE_NBB = 'aboveNbb'
    DELAYED_DELIVERY = 'delayedDelivery'
    ODD_LOT = 'oddLot'
    DOMESTIC_ARBITRAGE = 'domesticArbitrage'
    INTERNATIONAL_ARBITRAGE = 'internationalArbitrage'
    UNDERWRITER_OR_SYNDICATE = 'underwriterOrSyndicate'
    RISKLESS_PRINCIPAL = 'risklessPrincipal'
    VWAP = 'vwap'


class ShortSaleType(_Choice):
    IB_LOCATES = 'ibLocates'
    """IB locates and borrows the shares (accounts that clear with IB)."""
    CLEARING_BROKER = 'clearingBroker'
    """The clearing broker on file with IB lends the shares (6086=1)."""
    OTHER_BROKER = 'otherBroker'
    """Another broker lends the shares (6086=2, 114=N, 5700=MPID)."""
    EXEMPT = 'exempt'
    """Short exempt under SEC rule 201 (54=6, 1688)."""


class VolatilityPeriod(_Choice):
    """VolatType (6280)."""

    DAILY = 'daily'
    ANNUAL = 'annual'


class VolatilityReference(_Choice):
    """UnderlyingRefPrice (6279)."""

    MIDPOINT = 'midpoint'
    BID_OR_ASK = 'bidOrAsk'


class Hedge(_Choice):
    """HedgingType (6290): the hedge order IB sends when the option fills."""

    NONE = 'none'
    MARKET = 'market'
    LIMIT = 'limit'
    RELATIVE = 'relative'


class ExerciseType(_Choice):
    EXERCISE = 'exercise'
    LAPSE = 'lapse'
    """IB accepts only irrevocable lapses, on the last trading day."""


class AlgoType(_Choice):
    VWAP = 'vwap'
    PCT_VOL = 'pctVol'
    ARRIVAL_PX = 'arrivalPx'
    TWAP = 'twap'
    DARK_ICE = 'darkIce'
    ACCUMULATE_DISTRIBUTE = 'accumulateDistribute'
    ADAPTIVE = 'adaptive'
    CLOSE_PX = 'closePx'
    MIN_IMPACT = 'minImpact'
    BALANCE_IMPACT_RISK = 'balanceImpactRisk'


class Urgency(_Choice):
    NORMAL = 'normal'
    FLASH = 'flash'
    BACKGROUND = 'background'


class AllocStatus(_Choice):
    RECEIVED = 'received'
    """IB has the instruction; it decides after the allocation deadline."""
    ACCEPTED = 'accepted'
    REJECTED = 'rejected'
    UNKNOWN = 'unknown'


class UpdateType(_Choice):
    STATUS = 'status'
    FILL = 'fill'
    BUSTED = 'busted'
    CORRECTED = 'corrected'


# ---- order features ------------------------------------------------------------


@dataclass(slots=True, frozen=True)
class PegBest:
    """Peg-to-best (40=E2M) options; ``None`` leaves IB's default."""

    min_compete_size: int | None = None
    """Smallest size of the better orders to compete with (8411)."""
    compete_against_best_offset: float | Literal['upToMid'] | None = None
    """How far the price may move to compete (8412), or ``'upToMid'``."""
    even_mid_offset: float | None = None
    odd_mid_offset: float | None = None


@dataclass(slots=True, frozen=True)
class PegToStock:
    """Option order pegged to the stock price by a delta (40=P 18=s, BOX)."""

    starting_price: float
    """The first limit price (99)."""
    reference_price: float
    """The stock price the midpoint is compared with (6151)."""
    delta: float
    """Percent, -100 to 100 (6154)."""
    range: tuple[float, float] | None = None
    """The order is cancelled when the stock leaves it (6152, 6153)."""


@dataclass(slots=True, frozen=True)
class PegChange:
    """The peg moves ``amount`` per ``per_reference_change`` of the
    reference (6938, 6939); ``decrease`` moves it the other way."""

    amount: float
    per_reference_change: float
    decrease: bool = False


@dataclass(slots=True, frozen=True)
class PegToBenchmark:
    """Pegged-to-benchmark order (40=PB)."""

    starting_price: float
    reference_price: float
    """Price of the reference contract (6580)."""
    range: tuple[float, float] | None = None
    change: PegChange | None = None


@dataclass(slots=True, frozen=True)
class Volatility:
    """Server-managed volatility order (40=2 with 9816)."""

    percent: float
    """Implied volatility in percent (9816)."""
    period: VolatilityPeriod
    reference: VolatilityReference
    continuous_update: bool = False
    """Update the limit price as the volatility calculation changes."""
    hedge: Hedge = Hedge.NONE
    underlying_range: tuple[float, float] | None = None
    """The order is cancelled when the underlying leaves it."""


@dataclass(slots=True, frozen=True)
class AlgoWindow:
    """Start and end of an algo (8708, 8702), as TWS times
    (``'yyyymmdd-hh:mm:ss'`` UTC or ``'hh:mm:ss US/Eastern'``), and whether
    it may run past the end (8700)."""

    start: str | None = None
    end: str | None = None
    allow_past_end: bool = False


@dataclass(slots=True, frozen=True)
class Algo:
    """An IB algo (18=e, 847). Build one with a constructor, such as
    ``Algo.vwap(max_pct_vol=0.1)``; ``type`` says which one it is. IB runs
    algos in regular trading hours only; percentages are fractions (0.1 is
    10 %)."""

    VWAP: ClassVar[AlgoType] = AlgoType.VWAP
    PCT_VOL: ClassVar[AlgoType] = AlgoType.PCT_VOL
    ARRIVAL_PX: ClassVar[AlgoType] = AlgoType.ARRIVAL_PX
    TWAP: ClassVar[AlgoType] = AlgoType.TWAP
    DARK_ICE: ClassVar[AlgoType] = AlgoType.DARK_ICE
    ACCUMULATE_DISTRIBUTE: ClassVar[AlgoType] = AlgoType.ACCUMULATE_DISTRIBUTE
    ADAPTIVE: ClassVar[AlgoType] = AlgoType.ADAPTIVE
    CLOSE_PX: ClassVar[AlgoType] = AlgoType.CLOSE_PX
    MIN_IMPACT: ClassVar[AlgoType] = AlgoType.MIN_IMPACT
    BALANCE_IMPACT_RISK: ClassVar[AlgoType] = AlgoType.BALANCE_IMPACT_RISK

    type: AlgoType
    max_pct_vol: float | None = None
    pct_vol: float | None = None
    window: AlgoWindow | None = None
    no_take_liq: bool | None = None
    opt_out_closing_auction: bool | None = None
    """EU exchanges only (8720)."""
    include_block_trades: bool | None = None
    """Futures only (8762)."""
    risk_aversion: RiskAversion | None = None
    force_completion: bool | None = None
    display_size: int | None = None
    component_size: int | None = None
    time_between_orders: int | None = None
    """Seconds (8713)."""
    randomize_time: bool | None = None
    randomize_size: bool | None = None
    catch_up: bool | None = None
    wait_for_fill: bool | None = None
    priority: AdaptivePriority | None = None
    start: str | None = None

    @classmethod
    def vwap(
        cls,
        *,
        max_pct_vol: float | None = None,
        window: AlgoWindow = AlgoWindow(),
        no_take_liq: bool = False,
        opt_out_closing_auction: bool = False,
    ) -> Algo:
        """Stocks and futures."""
        return cls(
            AlgoType.VWAP,
            max_pct_vol=max_pct_vol,
            window=window,
            no_take_liq=no_take_liq,
            opt_out_closing_auction=opt_out_closing_auction,
        )

    @classmethod
    def percent_of_volume(
        cls,
        pct_vol: float,
        *,
        window: AlgoWindow = AlgoWindow(),
        no_take_liq: bool = False,
        include_block_trades: bool = False,
    ) -> Algo:
        """Percentage of volume (847=PctVol): stocks and futures."""
        return cls(
            AlgoType.PCT_VOL,
            pct_vol=pct_vol,
            window=window,
            no_take_liq=no_take_liq,
            include_block_trades=include_block_trades,
        )

    @classmethod
    def arrival_px(
        cls,
        max_pct_vol: float,
        risk_aversion: RiskAversion,
        *,
        window: AlgoWindow = AlgoWindow(),
        force_completion: bool = False,
    ) -> Algo:
        return cls(
            AlgoType.ARRIVAL_PX,
            max_pct_vol=max_pct_vol,
            risk_aversion=RiskAversion(risk_aversion),
            window=window,
            force_completion=force_completion,
        )

    @classmethod
    def twap(cls, *, window: AlgoWindow = AlgoWindow()) -> Algo:
        """Stocks, options and futures."""
        return cls(AlgoType.TWAP, window=window)

    @classmethod
    def dark_ice(cls, display_size: int, *, window: AlgoWindow = AlgoWindow()) -> Algo:
        """Stocks and futures."""
        return cls(AlgoType.DARK_ICE, display_size=display_size, window=window)

    @classmethod
    def accumulate_distribute(
        cls,
        component_size: int,
        *,
        time_between_orders: int | None = None,
        randomize_time: bool = False,
        randomize_size: bool = False,
        catch_up: bool = False,
        wait_for_fill: bool = False,
        window: AlgoWindow = AlgoWindow(),
    ) -> Algo:
        """Stocks, options and futures."""
        return cls(
            AlgoType.ACCUMULATE_DISTRIBUTE,
            component_size=component_size,
            time_between_orders=time_between_orders,
            randomize_time=randomize_time,
            randomize_size=randomize_size,
            catch_up=catch_up,
            wait_for_fill=wait_for_fill,
            window=window,
        )

    @classmethod
    def adaptive(cls, priority: AdaptivePriority) -> Algo:
        """Stocks, options and futures."""
        return cls(AlgoType.ADAPTIVE, priority=AdaptivePriority(priority))

    @classmethod
    def close_px(
        cls,
        max_pct_vol: float,
        risk_aversion: RiskAversion,
        *,
        start: str | None = None,
        force_completion: bool = False,
    ) -> Algo:
        return cls(
            AlgoType.CLOSE_PX,
            max_pct_vol=max_pct_vol,
            risk_aversion=RiskAversion(risk_aversion),
            start=start,
            force_completion=force_completion,
        )

    @classmethod
    def min_impact(cls, max_pct_vol: float) -> Algo:
        """Options."""
        return cls(AlgoType.MIN_IMPACT, max_pct_vol=max_pct_vol)

    @classmethod
    def balance_impact_risk(
        cls,
        max_pct_vol: float,
        risk_aversion: RiskAversion,
        *,
        force_completion: bool = False,
    ) -> Algo:
        """Options."""
        return cls(
            AlgoType.BALANCE_IMPACT_RISK,
            max_pct_vol=max_pct_vol,
            risk_aversion=RiskAversion(risk_aversion),
            force_completion=force_completion,
        )


@dataclass(slots=True, frozen=True)
class Decider:
    """Who decided or executed, by the short code IB assigned: give
    ``person`` or ``algo``."""

    person: str | None = None
    algo: str | None = None

    def __post_init__(self) -> None:
        if (self.person is None) == (self.algo is None):
            raise InvalidArgumentError(
                f'Decider got person={self.person!r} and algo={self.algo!r}; give '
                "one of them, for example Decider(person='P1')"
            )


@dataclass(slots=True, frozen=True)
class Mifir:
    """MiFIR transaction reporting (8237, 8243, 8254, 8255)."""

    decision: Decider | None = None
    execution: Decider | None = None


@dataclass(slots=True, frozen=True)
class ShortSale:
    """How the shares of a US stock short sale are located: build one with
    ``ShortSale.ib_locates()``, ``clearing_broker()``, ``other_broker(mpid)``
    or ``exempt(reason)``."""

    IB_LOCATES: ClassVar[ShortSaleType] = ShortSaleType.IB_LOCATES
    CLEARING_BROKER: ClassVar[ShortSaleType] = ShortSaleType.CLEARING_BROKER
    OTHER_BROKER: ClassVar[ShortSaleType] = ShortSaleType.OTHER_BROKER
    EXEMPT: ClassVar[ShortSaleType] = ShortSaleType.EXEMPT

    type: ShortSaleType
    mpid: str | None = None
    reason: ExemptReason | None = None

    @classmethod
    def ib_locates(cls) -> ShortSale:
        return cls(ShortSaleType.IB_LOCATES)

    @classmethod
    def clearing_broker(cls) -> ShortSale:
        return cls(ShortSaleType.CLEARING_BROKER)

    @classmethod
    def other_broker(cls, mpid: str) -> ShortSale:
        return cls(ShortSaleType.OTHER_BROKER, mpid=mpid)

    @classmethod
    def exempt(cls, reason: ExemptReason) -> ShortSale:
        return cls(ShortSaleType.EXEMPT, reason=ExemptReason(reason))


@dataclass(slots=True, frozen=True)
class Hkidr:
    """HKEX investor identification (8429 BCAN, 8431 CE number)."""

    short_code: int
    ce_number: str | None = None


@dataclass(slots=True, frozen=True)
class Facilitation:
    """An ISE facilitation or solicitation cross (6281 to 6286, 6390)."""

    cl_ord_id: str
    open_close: str
    capacity: Capacity
    clearing_firm: str = ''
    clearing_account: str = ''
    percentage: float | None = None
    """Share of the order the firm takes, in percent (6286)."""
    solicitation: bool = False
    """Solicitation instead of facilitation (6390); IB needs 500 or more."""


@dataclass(slots=True, frozen=True)
class Extras:
    """IB order tags that have no field in the TWS order, for
    ``orders.place_with`` and ``orders.place_combo``."""

    parent: str | None = None
    """ClOrdID of the parent order (6107): bracket, auto-stop, pair trade
    and delta-hedge children wait until it fills. Use ``trade.cl_ord_id``."""
    sender_location_id: str | None = None
    """Where the decision maker is (142); IB requires it on futures. The
    default is ``connect(sender_location_id=...)``."""
    allocations: tuple[tuple[str, float], ...] = ()
    """Pre-trade allocation (78/79/80): ``(sub-account, quantity)`` pairs."""
    disable_fa_close_first: bool = False
    """Allocate exactly, without IB's close-first logic (6806)."""
    strict_per_account_allocation: bool = False
    """Reject the whole order if an account fails the credit check (6240)."""
    delta_hedge: bool = False
    """Hedge order of the volatility order ``parent`` (6460)."""
    fx_conversion: bool = False
    """Currency conversion instead of FX trading (6707, CASH on IDEALPRO)."""
    use_net_price: bool = False
    """Bond prices include platform fees (6882)."""
    no_dark_pools: bool = False
    """Avoid dark pools when SMART routing (6595)."""
    staged: bool = False
    """Stage the order in the TWS blotter instead of sending it (6406)."""
    smart_strategy: SmartStrategy | None = None
    deactivate_on_close: bool = False
    """Deactivate an algo order at the close (6436)."""
    dividend_schedule: tuple[tuple[str, float], ...] = ()
    """Volatility orders: ``(yyyymmdd, value)`` dividends (6458)."""
    interest_schedule: tuple[tuple[str, float], ...] = ()
    """Volatility orders: ``(yyyymmdd, value)`` interest rates (6459)."""
    volatility_cap_percent: float | None = None
    """Reject when the volatility is this far through the market (6467)."""
    volatility_cap_ticks: float | None = None
    """The same in ticks (6468)."""
    hkidr: Hkidr | None = None
    close_odd_lot: bool = False
    """SEHK odd lot that only closes a position (8229=CLOSEODD)."""
    capacity: Capacity | None = None
    symbol_suffix: str | None = None
    """Symbol suffix (65), for sessions that IB sets up for ``55=BRK 65=B``."""
    facilitation: Facilitation | None = None


@dataclass(slots=True, frozen=True)
class Contract(tws.Contract):
    """The TWS contract as FIX sends it; ``ibkit.Contract`` works too."""

    con_id: int = 0
    """ContractID (6008); with it IB needs no other field."""
    sec_type: str = ''
    """SecurityType (167): ``STK``, ``OPT``, ``FUT``, ``FOP``, ``CASH``
    (IDEALPRO), ``CMDTY``, ``CFD``, ``FUND`` (FUNDSERV), ``CRYPTO`` (PAXOS)
    or ``BAG`` for a combo."""
    exchange: str = ''
    """ExDestination (100), for example ``SMART`` or ``IBUSOPT`` for US options."""
    local_symbol: str = ''
    """LocalSymbol (6035); with ``trading_class`` (6058) it names a derivative."""
    sec_id: str = ''
    """SecurityID (48) of type ``sec_id_type`` (22): a CUSIP, ISIN or FIGI."""


@dataclass(slots=True, frozen=True)
class Leg:
    """One leg of a combo for ``orders.place_combo``."""

    contract: tws.Contract
    side: Side
    ratio: float
    open_close: str = ''
    """LegPositionEffect: ``'O'`` open (the default when empty) or ``'C'``."""
    short_sale: ShortSale | None = None
    """A short stock leg (624=5 with 6215/6216, or 624=6 with 1689)."""
    clearing_firm: str = ''
    """Clearing firm of a stock leg (6680)."""
    cross: tuple[str, Side] | None = None
    """The facilitation side of this leg of an ISE spread cross: position
    effect (6396) and side (6401, opposite to the leg's side)."""


def _build(method: str, order: Order | None, *args: object) -> Order:
    """The order of IB's FIX builder ``method`` (``ibkit_fix::IbOrder``)."""
    base = None if order is None else wire(order)
    built = _ibkit.fix_order(method, base, [wire(a) for a in args])
    return from_wire(Order, built)


@dataclass(slots=True, frozen=True)
class Order:
    """The TWS order that IB's FIX tags are built from. Build one with a
    constructor, such as ``Order.midpoint_peg('buy', 100, 150)``, add IB's
    features with the builder methods (each returns a new order), and set
    other fields with ``dataclasses.replace``. ``None`` leaves a field unset."""

    action: str = ''
    """``'BUY'``, ``'SELL'`` or ``'SSHORT'`` (54)."""
    total_quantity: float = 0.0
    """OrderQty (38), up to 4 decimals for fractional shares."""
    order_type: str = ''
    lmt_price: float | None = None
    aux_price: float | None = None
    tif: str = ''
    """TimeInForce (59): ``DAY``, ``GTC``, ``IOC``, ``GTD``, ``OPG``,
    ``FOK``, or minutes for crypto (59=p)."""
    account: str = ''
    """Account (1); the default is the account of ``connect``."""
    cash_qty: float | None = None
    """CashOrderQty (152): cash quantity, for mutual funds and crypto."""
    outside_rth: bool = False
    """Trade outside regular trading hours (6205 ForceOnlyRTH off)."""
    allow_pre_open: bool = False
    """AllowPreOpen4RTH (6524)."""
    hidden: bool = False
    """Hidden order (111=0)."""
    display_size: int = 0
    """Iceberg order (111)."""
    discretionary_amt: float = 0.0
    """Discretionary order (388, 389)."""
    all_or_none: bool = False
    min_qty: int | None = None
    """MinQty (110)."""
    min_trade_qty: int | None = None
    """MinTradeQty (8415)."""
    order_ref: str = ''
    """OrderReference (6010)."""
    good_till_date: str = ''
    """ExpireTime (126) of a GTD order."""
    good_after_time: str = ''
    """EffectiveTime (168)."""
    not_held: bool = False
    """NotHeld (6287)."""
    sweep_to_fill: bool = False
    """SweepToFill (6102)."""
    imbalance_only: bool = False
    """ImbalanceOnly (6737)."""
    include_overnight: bool = False
    """IncludeOvernight (8534)."""
    use_price_mgmt_algo: bool | None = None
    """PriceMgmtAlgo (8339); ``None`` leaves IB's default."""
    professional_customer: bool = False
    """ProfessionalCustomer (6636)."""
    customer_account: str = ''
    """CustAccount (6207)."""
    origin: int = 0
    """CustomerOrFirm (204): 0 customer, 1 firm."""
    rule80_a: str = ''
    """Rule80A (47)."""
    open_close: str = 'O'
    """OpenClose (77)."""
    settling_firm: str = ''
    """ClearingFirm (439) of an execution-only order."""
    clearing_account: str = ''
    """ClearingAccount (440)."""
    designated_location: str = ''
    short_sale_slot: int = 0
    exempt_code: int = -1
    oca_group: str = ''
    oca_type: int = 0
    trigger_method: int = 0
    trigger_price: float | None = None
    adjusted_order_type: str = ''
    adjusted_stop_price: float | None = None
    adjusted_stop_limit_price: float | None = None
    adjusted_trailing_amount: float | None = None
    adjustable_trailing_unit: int = 0
    lmt_price_offset: float | None = None
    trailing_percent: float | None = None
    algo_strategy: str = ''
    algo_params: tuple[TagValue, ...] = ()
    smart_combo_routing_params: tuple[TagValue, ...] = ()
    order_conditions: tuple[OrderCondition, ...] = field(
        default=(), metadata={'wire': 'conditions'}
    )
    """The conditions of ``Order.conditions``."""
    conditions_cancel_order: bool = False
    conditions_ignore_rth: bool = False
    auction_strategy: int = 0
    starting_price: float | None = None
    stock_ref_price: float | None = None
    stock_range_lower: float | None = None
    stock_range_upper: float | None = None
    delta: float | None = None
    reference_price_type: int | None = None
    pegged_change_amount: float = 0.0
    reference_change_amount: float = 0.0
    is_pegged_change_amount_decrease: bool = False
    min_compete_size: int | None = None
    compete_against_best_offset: float | Literal['upToMid'] | None = None
    """How far the price may move to compete, or ``'upToMid'``."""
    mid_offset_at_whole: float | None = None
    mid_offset_at_half: float | None = None
    volatility_percent: float | None = field(
        default=None, metadata={'wire': 'volatility'}
    )
    """The volatility of ``Order.volatility`` (9816)."""
    volatility_type: int | None = None
    continuous_update: bool = False
    delta_neutral_order_type: str = ''
    hedge_type: str = ''
    hedge_param: str = ''
    manual_order_indicator: int | None = None
    ext_operator: str = ''
    mifid2_decision_maker: str = ''
    mifid2_decision_algo: str = ''
    mifid2_execution_trader: str = ''
    mifid2_execution_algo: str = ''
    post_to_ats: int | None = None
    deactivate: bool = False
    """Paused (6521); see ``trade.pause``."""
    what_if: bool = False

    # ---- TWS and IB order types (40) --------------------------------------------

    @classmethod
    def market(cls, side: SideLike, quantity: float) -> Order:
        return _build('market', None, Side(side), quantity)

    @classmethod
    def limit(cls, side: SideLike, quantity: float, limit: float) -> Order:
        return _build('limit', None, Side(side), quantity, limit)

    @classmethod
    def stop(cls, side: SideLike, quantity: float, stop: float) -> Order:
        return _build('stop', None, Side(side), quantity, stop)

    @classmethod
    def stop_limit(
        cls, side: SideLike, quantity: float, limit: float, stop: float
    ) -> Order:
        return _build('stop_limit', None, Side(side), quantity, limit, stop)

    @classmethod
    def market_on_close(cls, side: SideLike, quantity: float) -> Order:
        return _build('market_on_close', None, Side(side), quantity)

    @classmethod
    def limit_on_close(cls, side: SideLike, quantity: float, limit: float) -> Order:
        return _build('limit_on_close', None, Side(side), quantity, limit)

    @classmethod
    def market_if_touched(
        cls, side: SideLike, quantity: float, trigger: float
    ) -> Order:
        return _build('market_if_touched', None, Side(side), quantity, trigger)

    @classmethod
    def limit_if_touched(
        cls, side: SideLike, quantity: float, trigger: float, limit: float
    ) -> Order:
        return _build('limit_if_touched', None, Side(side), quantity, trigger, limit)

    @classmethod
    def relative(
        cls, side: SideLike, quantity: float, offset: float, limit: float
    ) -> Order:
        """Primary peg: bid plus ``offset`` for a buy, ask minus ``offset``
        for a sell."""
        return _build('relative', None, Side(side), quantity, offset, limit)

    @classmethod
    def market_peg(cls, side: SideLike, quantity: float, offset: float) -> Order:
        """Pegged to the other side of the market by ``offset``."""
        return _build('market_peg', None, Side(side), quantity, offset)

    @classmethod
    def midpoint_peg(cls, side: SideLike, quantity: float, limit: float) -> Order:
        return _build('midpoint_peg', None, Side(side), quantity, limit)

    @classmethod
    def passive_relative(
        cls, side: SideLike, quantity: float, offset: float, limit: float
    ) -> Order:
        return _build('passive_relative', None, Side(side), quantity, offset, limit)

    @classmethod
    def peg_to_best(
        cls,
        side: SideLike,
        quantity: float,
        limit: float,
        options: PegBest = PegBest(),
    ) -> Order:
        return _build('peg_to_best', None, Side(side), quantity, limit, options)

    @classmethod
    def peg_to_stock(cls, side: SideLike, quantity: float, peg: PegToStock) -> Order:
        return _build('peg_to_stock', None, Side(side), quantity, peg)

    @classmethod
    def peg_to_benchmark(
        cls, side: SideLike, quantity: float, peg: PegToBenchmark
    ) -> Order:
        return _build('peg_to_benchmark', None, Side(side), quantity, peg)

    @classmethod
    def trailing_stop(cls, side: SideLike, quantity: float, trail: Trail) -> Order:
        return _build('trailing_stop', None, Side(side), quantity, trail)

    @classmethod
    def trailing_stop_limit(
        cls,
        side: SideLike,
        quantity: float,
        limit: float,
        trail: Trail,
        limit_offset: float,
    ) -> Order:
        """The limit is ``limit_offset`` from the stop price when the stop
        triggers."""
        return _build(
            'trailing_stop_limit',
            None,
            Side(side),
            quantity,
            limit,
            trail,
            limit_offset,
        )

    @classmethod
    def snap_to_market(cls, side: SideLike, quantity: float, offset: float) -> Order:
        return _build('snap_to_market', None, Side(side), quantity, offset)

    @classmethod
    def snap_to_midpoint(cls, side: SideLike, quantity: float, offset: float) -> Order:
        return _build('snap_to_midpoint', None, Side(side), quantity, offset)

    @classmethod
    def midprice(
        cls, side: SideLike, quantity: float, price_cap: float | None = None
    ) -> Order:
        return _build('midprice', None, Side(side), quantity, price_cap)

    @classmethod
    def volatility(
        cls, side: SideLike, quantity: float, volatility: Volatility
    ) -> Order:
        return _build('volatility', None, Side(side), quantity, volatility)

    # ---- IB features (each returns a new order) ----------------------------------

    def algo(self, algo: Algo) -> Order:
        return _build('algo', self, algo)

    def oca(self, group: str, kind: OcaType) -> Order:
        """One-cancels-all group (583=``IBOCAGROUP <group>``, 6209)."""
        return _build('oca', self, group, OcaType(kind))

    def adjustable_stop(self, stop: AdjustableStop) -> Order:
        return _build('adjustable_stop', self, stop)

    def conditions(
        self,
        conditions: tuple[OrderCondition, ...] | list[OrderCondition],
        then: ConditionAction = ConditionAction.SUBMIT,
        outside_rth: bool = False,
    ) -> Order:
        """Submit or cancel the order when the conditions are met;
        conditions name their contract by ``con_id`` (6123)."""
        return _build(
            'conditions', self, tuple(conditions), ConditionAction(then), outside_rth
        )

    def cme(self, manual: bool, operator: str) -> Order:
        """CME tags required on futures: manual (1028=Y) or automated entry,
        and the operator (8089). SenderLocationID (142) comes from
        ``connect`` or ``Extras``."""
        return _build('cme', self, manual, operator)

    def mifir(self, mifir: Mifir) -> Order:
        return _build('mifir', self, mifir)

    def short_sale(self, short_sale: ShortSale) -> Order:
        return _build('short_sale', self, short_sale)

    def auction(self, strategy: AuctionStrategy) -> Order:
        return _build('auction', self, AuctionStrategy(strategy))

    def pair_trade(self, ratio: float) -> Order:
        """Child of a pair trade (6665=3, 6666); set ``Extras.parent`` to the
        first order's ClOrdID."""
        return _build('pair_trade', self, ratio)

    def trigger(self, method: TriggerMethod) -> Order:
        return _build('trigger', self, TriggerMethod(method))

    def ats_reroute(self, seconds: int) -> Order:
        """Rest ``seconds`` in the IBKR ATS before SMART routing (8405); it
        sets not held (6287=1), which IB needs for it."""
        return _build('ats_reroute', self, seconds)

    def non_guaranteed(self) -> Order:
        """SMART combo legs may fill apart (6248=1); IB requires it on
        stock-stock combos."""
        return _build('non_guaranteed', self)


@dataclass(slots=True, frozen=True)
class Allocation:
    """A post-trade allocation between clearing brokers (35=J)."""

    contract: tws.Contract
    action: str
    """``'BUY'``, ``'SELL'`` or ``'SSHORT'``."""
    quantity: float
    """All shares allocated (53)."""
    avg_price: float
    """The average price of all fills in the symbol and side (6)."""
    trade_date: str
    """``'YYYYMMDD'`` (75)."""
    brokers: tuple[tuple[str, float], ...]
    """``(clearing broker, quantity)`` pairs (79, 80)."""


@dataclass(slots=True, frozen=True)
class OnBehalfOf:
    """OnBehalfOfCompID (115) and OnBehalfOfSubID (116), for a service
    bureau that sends for its clients."""

    comp_id: str
    sub_id: str | None = None


@dataclass(slots=True, frozen=True)
class Tls:
    """Connect over TLS. ``ca_file`` is a PEM file with the CA or server
    certificate; the certificate must name ``server_name`` (default: the
    host)."""

    ca_file: str
    server_name: str | None = None


# ---- what IB sends -------------------------------------------------------------


@dataclass(slots=True, frozen=True)
class WhatIf:
    """The margin and commission of a what-if order; ``None`` where IB sent
    no value."""

    init_margin: float | None = None
    maint_margin: float | None = None
    equity_with_loan: float | None = None
    init_margin_before: float | None = None
    maint_margin_before: float | None = None
    equity_with_loan_before: float | None = None
    margin_currency: str | None = None
    commission: float | None = None
    min_commission: float | None = None
    max_commission: float | None = None
    commission_currency: str | None = None
    max_order_size: float | None = None
    market_price: float | None = None
    warning_text: str | None = None


@dataclass(slots=True, frozen=True)
class ExecutionReport:
    """One ExecutionReport (35=8), with IB's tags. Text fields are as IB
    sent them (empty when it sent none)."""

    order_id: str = ''
    cl_ord_id: str = ''
    orig_cl_ord_id: str = ''
    exec_id: str = ''
    exec_trans_type: str = ''
    exec_ref_id: str = ''
    exec_type: str = ''
    ord_status: str = ''
    ord_rej_reason: str = ''
    exec_restatement_reason: str = ''
    symbol: str = ''
    local_symbol: str = ''
    security_type: str = ''
    side: str = ''
    order_qty: float = 0.0
    leaves_qty: float = 0.0
    cum_qty: float = 0.0
    avg_px: float = 0.0
    last_shares: float = 0.0
    last_px: float = 0.0
    last_mkt: str = ''
    price: float = 0.0
    account: str = ''
    transact_time: str = ''
    text: str = ''
    multi_leg_reporting_type: str = ''
    leg_ref_id: str = ''
    combo_leg_info: str = ''
    short_sell_availability: str = ''
    """ShortSellAvailability (6236)."""
    liquidation: bool = False
    """A liquidation trade (6959)."""
    orphan_trade_type: str = ''
    """OrphanTradeType (8093)."""
    clearing_firm: str = ''
    clearing_account: str = ''
    settle_date: str = ''
    """SettlDate (64), for FX."""
    working_indicator: str = ''
    """WorkingIndicator (636)."""
    poss_resend: bool = False
    """PossResend (97)."""
    last_liquidity_ind: str = ''
    """LastLiquidityInd (851)."""
    exchange_exec_id: str = ''
    """ExchangeExecID (6568)."""
    gtc_expire_time: str = ''
    """GTCExpireTime (6596)."""
    pip_exchanges: str = ''
    """PipExchanges (6273)."""
    option_exercise_type: str = ''
    currency: str = ''
    ord_type: str = ''
    stop_px: float = 0.0
    time_in_force: str = ''
    security_exchange: str = ''
    ex_destination: str = ''
    exchange: str = ''
    """Exchange (6004)."""
    maturity_month_year: str = ''
    maturity_day: str = ''
    put_or_call: str = ''
    strike_price: float = 0.0
    what_if: WhatIf = WhatIf()


@dataclass(slots=True, frozen=True)
class Fill:
    """One execution of an order."""

    exec_id: str
    time: dt.datetime
    """TransactTime (60), or when the report arrived when IB sent none; the
    text IB sent is ``report.transact_time``."""
    shares: float
    price: float
    market: str
    """Where it executed (30); the clearing house of an exercise."""
    leg: str
    """LegRefID (654) of a combo leg fill; empty for the order itself."""
    report: ExecutionReport


@dataclass(slots=True, frozen=True)
class TradeUpdate:
    """A change of a FIX trade. ``type`` says which: ``STATUS``
    (``status``), ``FILL`` (``fill``), ``BUSTED`` (IB busted the fill
    ``exec_id``; it is gone from ``trade.fills``) or ``CORRECTED`` (IB
    corrected the fill ``exec_id`` to ``fill``)."""

    STATUS: ClassVar[UpdateType] = UpdateType.STATUS
    FILL: ClassVar[UpdateType] = UpdateType.FILL
    BUSTED: ClassVar[UpdateType] = UpdateType.BUSTED
    CORRECTED: ClassVar[UpdateType] = UpdateType.CORRECTED

    type: UpdateType
    status: TradeStatus | None = None
    fill: Fill | None = None
    exec_id: str | None = None


@dataclass(slots=True, frozen=True)
class Bulletin:
    """An IB bulletin (35=B)."""

    headline: str
    daily_new_id: str
    urgency: Urgency
    exchange: str


@dataclass(slots=True, frozen=True)
class AllocationAck:
    """IB's AllocationAck (35=P); ``status`` reads AllocStatus (87)."""

    alloc_id: str
    trade_date: str
    alloc_status: str
    reject_code: str
    text: str
    status: AllocStatus


@dataclass(slots=True, frozen=True)
class Message:
    """A FIX application message: its type (35) and ``(tag, value)``
    pairs."""

    msg_type: str
    fields: tuple[tuple[int, str], ...]
