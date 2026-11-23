"""The camelCase serde forms of the Rust types that cross the extension
boundary, as the Python layer reads and writes them. The extension sends
more keys than these; only the listed ones are read."""

from __future__ import annotations

from typing import Literal, TypedDict


class ComboLegWire(TypedDict):
    conId: int
    ratio: int
    action: str
    exchange: str
    openClose: int
    shortSaleSlot: int
    designatedLocation: str
    exemptCode: int


class DeltaNeutralContractWire(TypedDict):
    conId: int
    delta: float
    price: float


class ContractWire(TypedDict):
    conId: int
    symbol: str
    secType: str
    lastTradeDateOrContractMonth: str
    lastTradeDate: str
    strike: float
    right: str
    multiplier: str
    exchange: str
    primaryExchange: str
    currency: str
    localSymbol: str
    tradingClass: str
    includeExpired: bool
    secIdType: str
    secId: str
    description: str
    issuerId: str
    comboLegsDescrip: str
    comboLegs: list[ComboLegWire]
    deltaNeutralContract: DeltaNeutralContractWire | None


class OrderWire(TypedDict, total=False):
    """Written without the unset fields; the Rust side fills its defaults
    (``lmtPrice`` and ``auxPrice`` then read back as ``UNSET_DOUBLE``)."""

    action: str
    totalQuantity: float
    orderType: str
    lmtPrice: float
    auxPrice: float
    tif: str
    outsideRth: bool
    account: str
    transmit: bool
    orderRef: str
    parentId: int
    ocaGroup: str


class ContractDetailsWire(TypedDict):
    contract: ContractWire
    marketName: str
    longName: str
    minTick: float
    priceMagnifier: int
    orderTypes: str
    validExchanges: str
    industry: str
    category: str
    subcategory: str
    timeZoneId: str
    tradingHours: str
    liquidHours: str
    contractMonth: str
    realExpirationDate: str
    lastTradeTime: str
    underConId: int
    underSymbol: str
    underSecType: str
    stockType: str
    minSize: float
    sizeIncrement: float


class ContractDescriptionWire(TypedDict):
    contract: ContractWire
    derivativeSecTypes: list[str]


class QuoteWire(TypedDict):
    contract: ContractWire
    time: float | None
    data: Literal['live', 'frozen', 'delayed', 'delayedFrozen']
    bid: float | None
    bidSize: float | None
    ask: float | None
    askSize: float | None
    last: float | None
    lastSize: float | None
    volume: float | None
    open: float | None
    high: float | None
    low: float | None
    close: float | None


class ExecutionWire(TypedDict):
    execId: str
    time: str
    acctNumber: str
    exchange: str
    side: str
    shares: float
    price: float
    permId: int
    orderId: int
    cumQty: float
    avgPrice: float


class CommissionReportWire(TypedDict):
    execId: str
    commission: float
    currency: str


class CancelOptionsWire(TypedDict):
    manualTime: str | None
    extOperator: str | None
    manual: bool | None


class ExerciseOptionsWire(TypedDict):
    account: str | None
    overrideRules: bool
    manualTime: str | None
    customerAccount: str | None
    professionalCustomer: bool


class FillWire(TypedDict):
    contract: ContractWire
    execution: ExecutionWire
    commissionReport: CommissionReportWire
    realizedPnl: float | None
    time: float


TradeStatusWire = Literal[
    'pendingSubmit',
    'preSubmitted',
    'submitted',
    'pendingCancel',
    'filled',
    'cancelled',
    'inactive',
]


class StatusUpdateWire(TypedDict):
    type: Literal['status']
    status: TradeStatusWire


class FillUpdateWire(TypedDict):
    type: Literal['fill']
    fill: FillWire


TradeUpdateWire = StatusUpdateWire | FillUpdateWire
