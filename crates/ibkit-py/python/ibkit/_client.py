"""The clients of ``ibkit.connect`` (blocking) and ``ibkit.connect_async``
(asyncio). Each sync class has an async twin with the same names and
parameters; the async methods that wait for TWS are coroutines, and the
ones that only send (place, stream, cancel, modify) return at once."""

from __future__ import annotations

import builtins
import dataclasses
import datetime as dt
from collections.abc import (
    AsyncIterator,
    Callable,
    Generator,
    Iterator,
    Mapping,
    Sequence,
)
from types import TracebackType
from typing import Any, Generic, Protocol, Self, TypeVar, Unpack

from . import _ibkit
from ._wire import (
    CancelOptionsWire,
    ContractWire,
    ExerciseOptionsWire,
    FillWire,
    TradeStatusWire,
    TradeUpdateWire,
)
from .errors import InvalidArgumentError
from .models import (
    AccountSnapshot,
    AccountTag,
    AccountUpdate,
    AccountValue,
    AdvisorData,
    Bar,
    BarSize,
    Bulletin,
    CompletedOrder,
    ConfigUpdate,
    ConfigUpdateResult,
    Contract,
    ContractDescription,
    ContractDetails,
    DepthExchange,
    DisplayGroupContract,
    ExecutionFilter,
    ExerciseAction,
    FamilyCode,
    Fill,
    GenericTick,
    Greeks,
    HistogramData,
    LogLevel,
    MarketData,
    NewsArticle,
    NewsHeadline,
    NewsProvider,
    OptionChain,
    Order,
    OrderBook,
    OrderBound,
    OrderChanges,
    OrderPreview,
    OrderState,
    Period,
    Pnl,
    Position,
    PriceIncrement,
    Quote,
    ScannerSubscription,
    ScanResult,
    Schedule,
    SmartComponent,
    SoftDollarTier,
    TagValue,
    Tick,
    TickKind,
    TradeStatus,
    TradeUpdate,
    TwsConfig,
    UserInfo,
    Verify,
    VerifyChallenge,
    WhatToShow,
    WshFilter,
    _layout,
    decode,
    fill_from_wire,
    from_wire,
    update_from_wire,
    wire,
)

__all__ = [
    'Account',
    'Advisor',
    'AsyncAccount',
    'AsyncAdvisor',
    'AsyncBarStream',
    'AsyncBulletinStream',
    'AsyncClient',
    'AsyncContracts',
    'AsyncDepthStream',
    'AsyncDisplayGroupStream',
    'AsyncDisplayGroups',
    'AsyncHistory',
    'AsyncMarket',
    'AsyncNews',
    'AsyncOrders',
    'AsyncPnlStream',
    'AsyncQuoteStream',
    'AsyncScanStream',
    'AsyncScanner',
    'AsyncTickStream',
    'AsyncTrade',
    'AsyncWsh',
    'BarStream',
    'BulletinStream',
    'Client',
    'Connecting',
    'Contracts',
    'DepthStream',
    'DisplayGroupStream',
    'DisplayGroups',
    'History',
    'Market',
    'News',
    'Orders',
    'PnlStream',
    'QuoteStream',
    'ScanStream',
    'Scanner',
    'TickStream',
    'Trade',
    'Wsh',
    'connect',
    'connect_async',
]

T = TypeVar('T')

#: The arguments of ``SdkClientCore.connect`` before ``blocking``.
_ConnectArgs = tuple[
    str,
    int,
    int,
    float,
    float | None,
    bool,
    str,
    str,
    str,
    str,
    tuple[str, str, str | None, Callable[[str, str | None], tuple[str, str | None]]]
    | None,
]


def _connect_args(
    host: str,
    port: int,
    client_id: int,
    timeout: float,
    request_timeout: float | None,
    readonly: bool,
    account: str,
    market_data: MarketData,
    connect_options: str,
    optional_capabilities: str,
    verify: Verify | None,
) -> _ConnectArgs:
    signed = None
    if verify is not None:
        sign = verify.sign

        def answer(api_data: str, xyz_challenge: str | None) -> tuple[str, str | None]:
            a = sign(VerifyChallenge(api_data, xyz_challenge))
            return (a.api_data, a.xyz_response)

        signed = (verify.api_name, verify.api_version, verify.opaque_isv_key, answer)
    return (
        host,
        port,
        client_id,
        timeout,
        request_timeout,
        readonly,
        account,
        MarketData(market_data).value,
        connect_options,
        optional_capabilities,
        signed,
    )


def connect(
    host: str = '127.0.0.1',
    port: int = 7497,
    client_id: int = 1,
    *,
    timeout: float = 4.0,
    request_timeout: float | None = 60.0,
    readonly: bool = False,
    account: str = '',
    market_data: MarketData = MarketData.LIVE,
    connect_options: str = '',
    optional_capabilities: str = '',
    verify: Verify | None = None,
) -> Client:
    """Connect to TWS or IB Gateway and load the account state.

    The usual ports: TWS 7497 (paper) and 7496 (live), IB Gateway 4002
    (paper) and 4001 (live). Each connection to one TWS needs its own
    ``client_id``. ``timeout`` bounds the connect and the startup load;
    ``request_timeout`` bounds each request (``None`` waits forever).
    ``account`` is the default of the ``client.account`` calls.
    ``connect_options`` are extra options of the API handshake, for example
    ``'+PACEAPI'``; ``verify`` verifies a registered API vendor (an
    exception of its ``sign`` fails the connect). Use the client as a
    context manager to close it at the end.
    """
    args = _connect_args(
        host,
        port,
        client_id,
        timeout,
        request_timeout,
        readonly,
        account,
        market_data,
        connect_options,
        optional_capabilities,
        verify,
    )
    return Client(_ibkit.SdkClientCore.connect(*args, True))


def connect_async(
    host: str = '127.0.0.1',
    port: int = 7497,
    client_id: int = 1,
    *,
    timeout: float = 4.0,
    request_timeout: float | None = 60.0,
    readonly: bool = False,
    account: str = '',
    market_data: MarketData = MarketData.LIVE,
    connect_options: str = '',
    optional_capabilities: str = '',
    verify: Verify | None = None,
) -> Connecting:
    """Like ``connect``, for asyncio: ``ib = await connect_async()`` or
    ``async with connect_async() as ib:`` (closes at the end)."""
    return Connecting(
        _connect_args(
            host,
            port,
            client_id,
            timeout,
            request_timeout,
            readonly,
            account,
            market_data,
            connect_options,
            optional_capabilities,
            verify,
        )
    )


class Connecting:
    """A connection in progress; await it, or use it with ``async with``."""

    def __init__(self, args: _ConnectArgs) -> None:
        self._args: _ConnectArgs = args
        self._client: AsyncClient | None = None

    async def _connect(self) -> AsyncClient:
        core = await _ibkit.SdkClientCore.connect(*self._args, False)
        return AsyncClient(core)

    def __await__(self) -> Generator[Any, None, AsyncClient]:
        return self._connect().__await__()

    async def __aenter__(self) -> AsyncClient:
        self._client = await self._connect()
        return self._client

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        if self._client is not None:
            await self._client.close()


# ---- clients -------------------------------------------------------------------


class Client:
    """A connection to TWS or IB Gateway; made by ``ibkit.connect``."""

    contracts: Contracts
    market: Market
    history: History
    orders: Orders
    account: Account
    advisor: Advisor
    scanner: Scanner
    news: News
    wsh: Wsh
    display_groups: DisplayGroups

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core
        self.contracts = Contracts(core)
        self.market = Market(core)
        self.history = History(core)
        self.orders = Orders(core)
        self.account = Account(core)
        self.advisor = Advisor(core)
        self.scanner = Scanner(core)
        self.news = News(core)
        self.wsh = Wsh(core)
        self.display_groups = DisplayGroups(core)

    @property
    def is_connected(self) -> bool:
        return self._core.is_connected()

    @property
    def accounts(self) -> list[str]:
        """The accounts this login can trade."""
        return self._core.accounts()

    @property
    def server_version(self) -> int:
        """The API version that TWS or IB Gateway speaks."""
        return self._core.server_version()

    def server_time(self) -> dt.datetime:
        """The time of the TWS host, to the millisecond from server version
        197, else to the second."""
        return decode(dt.datetime, self._core.server_time(True))

    def set_log_level(self, level: LogLevel) -> None:
        """How much TWS writes to its API log from now on."""
        self._core.set_log_level(LogLevel(level).value)

    def user_info(self) -> UserInfo:
        """Information about the login (server version 167 or newer)."""
        return from_wire(UserInfo, self._core.user_info(True))

    def config(self) -> TwsConfig:
        """The TWS API settings (server version 219 or newer)."""
        return from_wire(TwsConfig, self._core.config(True))

    def update_config(self, update: ConfigUpdate) -> ConfigUpdateResult:
        """Change TWS API settings (server version 221 or newer). Read the
        result's ``errors`` and ``warnings``: TWS can refuse a change
        without a TWS error."""
        return from_wire(
            ConfigUpdateResult, self._core.update_config(wire(update), True)
        )

    def close(self) -> None:
        """Close the connection after the requests sent so far have gone out
        (at most 1 s). Open streams end and pending calls fail."""
        self._core.close(True)

    def __enter__(self) -> Self:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self.close()


class AsyncClient:
    """A connection to TWS or IB Gateway; made by ``ibkit.connect_async``."""

    contracts: AsyncContracts
    market: AsyncMarket
    history: AsyncHistory
    orders: AsyncOrders
    account: AsyncAccount
    advisor: AsyncAdvisor
    scanner: AsyncScanner
    news: AsyncNews
    wsh: AsyncWsh
    display_groups: AsyncDisplayGroups

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core
        self.contracts = AsyncContracts(core)
        self.market = AsyncMarket(core)
        self.history = AsyncHistory(core)
        self.orders = AsyncOrders(core)
        self.account = AsyncAccount(core)
        self.advisor = AsyncAdvisor(core)
        self.scanner = AsyncScanner(core)
        self.news = AsyncNews(core)
        self.wsh = AsyncWsh(core)
        self.display_groups = AsyncDisplayGroups(core)

    @property
    def is_connected(self) -> bool:
        return self._core.is_connected()

    @property
    def accounts(self) -> list[str]:
        """The accounts this login can trade."""
        return self._core.accounts()

    @property
    def server_version(self) -> int:
        """The API version that TWS or IB Gateway speaks."""
        return self._core.server_version()

    async def server_time(self) -> dt.datetime:
        """The time of the TWS host, to the millisecond from server version
        197, else to the second."""
        return decode(dt.datetime, await self._core.server_time(False))

    def set_log_level(self, level: LogLevel) -> None:
        """How much TWS writes to its API log from now on."""
        self._core.set_log_level(LogLevel(level).value)

    async def user_info(self) -> UserInfo:
        """Information about the login (server version 167 or newer)."""
        return from_wire(UserInfo, await self._core.user_info(False))

    async def config(self) -> TwsConfig:
        """The TWS API settings (server version 219 or newer)."""
        return from_wire(TwsConfig, await self._core.config(False))

    async def update_config(self, update: ConfigUpdate) -> ConfigUpdateResult:
        """Change TWS API settings (server version 221 or newer). Read the
        result's ``errors`` and ``warnings``: TWS can refuse a change
        without a TWS error."""
        return from_wire(
            ConfigUpdateResult, await self._core.update_config(wire(update), False)
        )

    async def close(self) -> None:
        """Close the connection after the requests sent so far have gone out
        (at most 1 s). Open streams end and pending calls fail."""
        await self._core.close(False)

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        await self.close()


# ---- streams -------------------------------------------------------------------


class _StreamCore(Protocol):
    def next(self, blocking: bool) -> Any: ...
    def close(self) -> None: ...


class _Stream(Generic[T]):
    """Iteration and the ``with`` block of a stream: leaving the loop or
    the block closes it."""

    def __init__(self, core: _StreamCore, item: Callable[[Any], T]) -> None:
        self._stream: _StreamCore = core
        self._item: Callable[[Any], T] = item

    def __iter__(self) -> Iterator[T]:
        try:
            while True:
                value = self._stream.next(True)
                if value is None:
                    return
                yield self._item(value)
        finally:
            # Leaving the loop (break, return, an error) closes the stream.
            self._stream.close()

    def __enter__(self) -> Self:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self._stream.close()


class _AsyncStream(Generic[T]):
    """``async for`` and ``async with`` of a stream: leaving the loop or the
    block closes it."""

    def __init__(self, core: _StreamCore, item: Callable[[Any], T]) -> None:
        self._stream: _StreamCore = core
        self._item: Callable[[Any], T] = item

    async def __aiter__(self) -> AsyncIterator[T]:
        try:
            while True:
                value = await self._stream.next(False)
                if value is None:
                    return
                yield self._item(value)
        finally:
            # After a break, asyncio runs this when it finalizes the loop.
            self._stream.close()

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self._stream.close()


class QuoteStream(_Stream[Quote]):
    """The quotes of one contract as they change. A slow reader gets the
    latest quote, not every one in between. The iteration ends with
    ``RequestError`` when TWS refuses the subscription; ``close()`` from
    another thread ends a waiting loop."""

    def __init__(self, core: _ibkit.QuoteStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Quote, value))
        self._core: _ibkit.QuoteStreamCore = core

    @property
    def contract(self) -> Contract:
        return self.latest.contract

    @property
    def latest(self) -> Quote:
        """The quote now, without waiting."""
        return from_wire(Quote, self._core.latest())

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncQuoteStream(_AsyncStream[Quote]):
    """The quotes of one contract as they change. A slow reader gets the
    latest quote, not every one in between. The iteration ends with
    ``RequestError`` when TWS refuses the subscription; ``close()`` from
    another task ends a waiting loop."""

    def __init__(self, core: _ibkit.QuoteStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Quote, value))
        self._core: _ibkit.QuoteStreamCore = core

    @property
    def contract(self) -> Contract:
        return self.latest.contract

    @property
    def latest(self) -> Quote:
        """The quote now, without waiting."""
        return from_wire(Quote, self._core.latest())

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class DepthStream(_Stream[OrderBook]):
    """The order book of one contract after each change. A slow reader gets
    the book after every change that has arrived."""

    def __init__(self, core: _ibkit.DepthStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(OrderBook, value))
        self._core: _ibkit.DepthStreamCore = core

    @property
    def latest(self) -> OrderBook:
        """The book now, without waiting."""
        return from_wire(OrderBook, self._core.latest())

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncDepthStream(_AsyncStream[OrderBook]):
    """The order book of one contract after each change. A slow reader gets
    the book after every change that has arrived."""

    def __init__(self, core: _ibkit.DepthStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(OrderBook, value))
        self._core: _ibkit.DepthStreamCore = core

    @property
    def latest(self) -> OrderBook:
        """The book now, without waiting."""
        return from_wire(OrderBook, self._core.latest())

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class TickStream(_Stream[Tick]):
    """Every tick of one subscription, in order."""

    def __init__(self, core: _ibkit.TickStreamCore) -> None:
        super().__init__(core, lambda value: decode(Tick, value))
        self._core: _ibkit.TickStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncTickStream(_AsyncStream[Tick]):
    """Every tick of one subscription, in order."""

    def __init__(self, core: _ibkit.TickStreamCore) -> None:
        super().__init__(core, lambda value: decode(Tick, value))
        self._core: _ibkit.TickStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class BarStream(_Stream[Bar]):
    """Bars as they come: five-second bars (``market.bars``), or historical
    bars and their updates (``history.stream``), where a bar with the time
    of the one before replaces it."""

    def __init__(self, core: _ibkit.BarStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Bar, value))
        self._core: _ibkit.BarStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncBarStream(_AsyncStream[Bar]):
    """Bars as they come: five-second bars (``market.bars``), or historical
    bars and their updates (``history.stream``), where a bar with the time
    of the one before replaces it."""

    def __init__(self, core: _ibkit.BarStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Bar, value))
        self._core: _ibkit.BarStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class PnlStream(_Stream[Pnl]):
    """P&L updates of an account or a position, about once a second."""

    def __init__(self, core: _ibkit.PnlStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Pnl, value))
        self._core: _ibkit.PnlStreamCore = core

    @property
    def latest(self) -> Pnl:
        """The P&L now, without waiting."""
        return from_wire(Pnl, self._core.latest())

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncPnlStream(_AsyncStream[Pnl]):
    """P&L updates of an account or a position, about once a second."""

    def __init__(self, core: _ibkit.PnlStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Pnl, value))
        self._core: _ibkit.PnlStreamCore = core

    @property
    def latest(self) -> Pnl:
        """The P&L now, without waiting."""
        return from_wire(Pnl, self._core.latest())

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AccountValueStream(_Stream[AccountValue]):
    """Account values: the values now, then each one that changes (TWS
    sends changes about every three minutes)."""

    def __init__(self, core: _ibkit.AccountValueStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(AccountValue, value))
        self._core: _ibkit.AccountValueStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncAccountValueStream(_AsyncStream[AccountValue]):
    """Account values: the values now, then each one that changes (TWS
    sends changes about every three minutes)."""

    def __init__(self, core: _ibkit.AccountValueStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(AccountValue, value))
        self._core: _ibkit.AccountValueStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AccountUpdateStream(_Stream[AccountUpdate]):
    """The changes to the values and the portfolio of one account:
    ``ValueUpdate``, ``PortfolioUpdate`` and ``TimeUpdate``."""

    def __init__(self, core: _ibkit.AccountUpdateStreamCore) -> None:
        super().__init__(core, lambda value: decode(AccountUpdate, value))
        self._core: _ibkit.AccountUpdateStreamCore = core

    @property
    def latest(self) -> AccountSnapshot:
        """The values and the portfolio now, without waiting."""
        return from_wire(AccountSnapshot, self._core.latest())

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncAccountUpdateStream(_AsyncStream[AccountUpdate]):
    """The changes to the values and the portfolio of one account:
    ``ValueUpdate``, ``PortfolioUpdate`` and ``TimeUpdate``."""

    def __init__(self, core: _ibkit.AccountUpdateStreamCore) -> None:
        super().__init__(core, lambda value: decode(AccountUpdate, value))
        self._core: _ibkit.AccountUpdateStreamCore = core

    @property
    def latest(self) -> AccountSnapshot:
        """The values and the portfolio now, without waiting."""
        return from_wire(AccountSnapshot, self._core.latest())

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class PositionStream(_Stream[Position]):
    """The positions of every account of the login: the positions now,
    then each one that changes, also one that closed (quantity 0)."""

    def __init__(self, core: _ibkit.PositionStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Position, value))
        self._core: _ibkit.PositionStreamCore = core

    @property
    def latest(self) -> list[Position]:
        """The open positions now, without waiting."""
        return [from_wire(Position, p) for p in self._core.latest()]

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncPositionStream(_AsyncStream[Position]):
    """The positions of every account of the login: the positions now,
    then each one that changes, also one that closed (quantity 0)."""

    def __init__(self, core: _ibkit.PositionStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Position, value))
        self._core: _ibkit.PositionStreamCore = core

    @property
    def latest(self) -> list[Position]:
        """The open positions now, without waiting."""
        return [from_wire(Position, p) for p in self._core.latest()]

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class ModelPositionStream(_Stream[Position]):
    """The positions of an advisor model: the positions now, then each one
    that changes."""

    def __init__(self, core: _ibkit.ModelPositionStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Position, value))
        self._core: _ibkit.ModelPositionStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncModelPositionStream(_AsyncStream[Position]):
    """The positions of an advisor model: the positions now, then each one
    that changes."""

    def __init__(self, core: _ibkit.ModelPositionStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Position, value))
        self._core: _ibkit.ModelPositionStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class NewsTickStream(_Stream[NewsHeadline]):
    """Live news headlines about one contract."""

    def __init__(self, core: _ibkit.NewsTickStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(NewsHeadline, value))
        self._core: _ibkit.NewsTickStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncNewsTickStream(_AsyncStream[NewsHeadline]):
    """Live news headlines about one contract."""

    def __init__(self, core: _ibkit.NewsTickStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(NewsHeadline, value))
        self._core: _ibkit.NewsTickStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class OrderBoundStream(_Stream[OrderBound]):
    """Each order that TWS binds to an API order id."""

    def __init__(self, core: _ibkit.OrderBoundStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(OrderBound, value))
        self._core: _ibkit.OrderBoundStreamCore = core

    def close(self) -> None:
        """Stop the stream."""
        self._core.close()


class AsyncOrderBoundStream(_AsyncStream[OrderBound]):
    """Each order that TWS binds to an API order id."""

    def __init__(self, core: _ibkit.OrderBoundStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(OrderBound, value))
        self._core: _ibkit.OrderBoundStreamCore = core

    def close(self) -> None:
        """Stop the stream."""
        self._core.close()


class ScanStream(_Stream[list[ScanResult]]):
    """The result sets of a scanner subscription. A slow reader gets the
    latest set, not every one in between."""

    def __init__(self, core: _ibkit.ScanStreamCore) -> None:
        super().__init__(core, lambda value: [from_wire(ScanResult, r) for r in value])
        self._core: _ibkit.ScanStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncScanStream(_AsyncStream[list[ScanResult]]):
    """The result sets of a scanner subscription. A slow reader gets the
    latest set, not every one in between."""

    def __init__(self, core: _ibkit.ScanStreamCore) -> None:
        super().__init__(core, lambda value: [from_wire(ScanResult, r) for r in value])
        self._core: _ibkit.ScanStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class BulletinStream(_Stream[Bulletin]):
    """IB's news bulletins as they arrive."""

    def __init__(self, core: _ibkit.BulletinStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Bulletin, value))
        self._core: _ibkit.BulletinStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class AsyncBulletinStream(_AsyncStream[Bulletin]):
    """IB's news bulletins as they arrive."""

    def __init__(self, core: _ibkit.BulletinStreamCore) -> None:
        super().__init__(core, lambda value: from_wire(Bulletin, value))
        self._core: _ibkit.BulletinStreamCore = core

    def close(self) -> None:
        """Cancel the subscription."""
        self._core.close()


class DisplayGroupStream(_Stream[DisplayGroupContract]):
    """The contract of one display group: the one now, then each one the
    user picks in TWS."""

    def __init__(
        self,
        core: _ibkit.DisplayGroupStreamCore,
        handle: _ibkit.DisplayGroupHandleCore,
    ) -> None:
        super().__init__(core, lambda value: decode(DisplayGroupContract, value))
        self._core: _ibkit.DisplayGroupStreamCore = core
        self._handle: _ibkit.DisplayGroupHandleCore = handle

    def update(self, contract: DisplayGroupContract) -> None:
        """Set the group's contract: every TWS window of the group shows it.
        ``DisplayEmpty()`` clears it; TWS cannot select a combo this way. It
        works while another thread or task waits for the next contract."""
        self._handle.update(wire(contract))

    def close(self) -> None:
        """Unsubscribe from the group."""
        self._core.close()


class AsyncDisplayGroupStream(_AsyncStream[DisplayGroupContract]):
    """The contract of one display group: the one now, then each one the
    user picks in TWS."""

    def __init__(
        self,
        core: _ibkit.DisplayGroupStreamCore,
        handle: _ibkit.DisplayGroupHandleCore,
    ) -> None:
        super().__init__(core, lambda value: decode(DisplayGroupContract, value))
        self._core: _ibkit.DisplayGroupStreamCore = core
        self._handle: _ibkit.DisplayGroupHandleCore = handle

    def update(self, contract: DisplayGroupContract) -> None:
        """Set the group's contract: every TWS window of the group shows it.
        ``DisplayEmpty()`` clears it; TWS cannot select a combo this way. It
        works while another thread or task waits for the next contract."""
        self._handle.update(wire(contract))

    def close(self) -> None:
        """Unsubscribe from the group."""
        self._core.close()


# ---- contracts -----------------------------------------------------------------


class Contracts:
    """Contract lookup and reference data: ``client.contracts``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def resolve(self, contract: Contract) -> Contract:
        """The one contract that ``contract`` describes, with its ``con_id``.
        A contract with a ``con_id`` and an exchange returns as it is.

        Raises ``ContractNotFoundError`` when IB knows no such contract and
        ``AmbiguousContractError`` (with ``candidates``) when several match.
        """
        wire_contract: ContractWire = self._core.resolve(wire(contract), True)
        return from_wire(Contract, wire_contract)

    def stock(self, symbol: str) -> Contract:
        """The US stock ``symbol``, SMART-routed in USD."""
        return self.resolve(Contract.stock(symbol))

    def details(self, contract: Contract) -> list[ContractDetails]:
        """Full details of every contract that matches ``contract``."""
        return [
            from_wire(ContractDetails, d)
            for d in self._core.details(wire(contract), True)
        ]

    def search(self, pattern: str) -> list[ContractDescription]:
        """Contracts whose symbol or company name starts with ``pattern``."""
        return [
            from_wire(ContractDescription, d) for d in self._core.search(pattern, True)
        ]

    def option_chains(
        self, underlying: Contract, *, exchange: str | None = None
    ) -> list[OptionChain]:
        """The option chains of ``underlying`` (a stock, index or future),
        one per exchange and trading class. ``exchange`` is the exchange of
        a future's options (``None`` for a stock or an index). An
        underlying without a ``con_id`` is resolved first."""
        return [
            from_wire(OptionChain, c)
            for c in self._core.option_chains(wire(underlying), exchange, True)
        ]

    def market_rule(self, rule_id: int) -> list[PriceIncrement]:
        """The price increments of market rule ``rule_id`` (from
        ``ContractDetails.market_rule_ids``)."""
        return [
            from_wire(PriceIncrement, p) for p in self._core.market_rule(rule_id, True)
        ]

    def smart_components(self, bbo_exchange: str) -> list[SmartComponent]:
        """The exchanges that SMART routes to, for ``Quote.bbo_exchange``."""
        return [
            from_wire(SmartComponent, c)
            for c in self._core.smart_components(bbo_exchange, True)
        ]


class AsyncContracts:
    """Contract lookup and reference data: ``client.contracts``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    async def resolve(self, contract: Contract) -> Contract:
        """The one contract that ``contract`` describes, with its ``con_id``.
        A contract with a ``con_id`` and an exchange returns as it is.

        Raises ``ContractNotFoundError`` when IB knows no such contract and
        ``AmbiguousContractError`` (with ``candidates``) when several match.
        """
        wire_contract: ContractWire = await self._core.resolve(wire(contract), False)
        return from_wire(Contract, wire_contract)

    async def stock(self, symbol: str) -> Contract:
        """The US stock ``symbol``, SMART-routed in USD."""
        return await self.resolve(Contract.stock(symbol))

    async def details(self, contract: Contract) -> list[ContractDetails]:
        """Full details of every contract that matches ``contract``."""
        return [
            from_wire(ContractDetails, d)
            for d in await self._core.details(wire(contract), False)
        ]

    async def search(self, pattern: str) -> list[ContractDescription]:
        """Contracts whose symbol or company name starts with ``pattern``."""
        return [
            from_wire(ContractDescription, d)
            for d in await self._core.search(pattern, False)
        ]

    async def option_chains(
        self, underlying: Contract, *, exchange: str | None = None
    ) -> list[OptionChain]:
        """The option chains of ``underlying`` (a stock, index or future),
        one per exchange and trading class. ``exchange`` is the exchange of
        a future's options (``None`` for a stock or an index). An
        underlying without a ``con_id`` is resolved first."""
        return [
            from_wire(OptionChain, c)
            for c in await self._core.option_chains(wire(underlying), exchange, False)
        ]

    async def market_rule(self, rule_id: int) -> list[PriceIncrement]:
        """The price increments of market rule ``rule_id`` (from
        ``ContractDetails.market_rule_ids``)."""
        return [
            from_wire(PriceIncrement, p)
            for p in await self._core.market_rule(rule_id, False)
        ]

    async def smart_components(self, bbo_exchange: str) -> list[SmartComponent]:
        """The exchanges that SMART routes to, for ``Quote.bbo_exchange``."""
        return [
            from_wire(SmartComponent, c)
            for c in await self._core.smart_components(bbo_exchange, False)
        ]


# ---- market data ---------------------------------------------------------------


class Market:
    """Market data: ``client.market``. The streams cancel their
    subscription when they close."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def quote(self, contract: Contract) -> Quote:
        """One snapshot of ``contract``'s quote. A TWS error (for example 354,
        no market data subscription) raises ``RequestError``."""
        return from_wire(Quote, self._core.quote(wire(contract), True))

    def quote_with(
        self,
        contract: Contract,
        *,
        regulatory: bool = False,
        options: Sequence[TagValue] = (),
    ) -> Quote:
        """One snapshot of ``contract``'s quote, like ``quote``. A
        ``regulatory`` snapshot is the NBBO of a US stock or option from
        every exchange, for a login without the streaming subscription:
        IB charges 0.01 USD for each one, allows one a minute, and has none
        for paper accounts. ``options`` are TWS's ``mktDataOptions``."""
        return from_wire(
            Quote,
            self._core.quote_with(wire(contract), regulatory, wire(options), True),
        )

    def stream(
        self,
        contract: Contract,
        *,
        generic_ticks: Sequence[GenericTick] = (),
        generic_only: bool = False,
        options: Sequence[TagValue] = (),
    ) -> QuoteStream:
        """Stream ``contract``'s quote: iterate for the quote after each
        change. ``generic_ticks`` adds extra data, such as option volume;
        ``generic_only`` sends only that data, without bid, ask and last.
        ``options`` are TWS's ``mktDataOptions``. One contract has one open
        stream at a time."""
        ticks = [GenericTick(t).value for t in generic_ticks]
        return QuoteStream(
            self._core.stream(wire(contract), ticks, generic_only, wire(options))
        )

    def set_data(self, market_data: MarketData) -> None:
        """Which market data TWS sends from now on."""
        self._core.set_data(MarketData(market_data).value)

    def depth(
        self,
        contract: Contract,
        *,
        rows: int = 5,
        smart: bool = False,
        options: Sequence[TagValue] = (),
    ) -> DepthStream:
        """Stream ``contract``'s order book, ``rows`` levels on each side.
        ``smart`` aggregates the depth of every exchange that SMART routes
        to."""
        return DepthStream(self._core.depth(wire(contract), rows, smart, wire(options)))

    def depth_exchanges(self) -> list[DepthExchange]:
        """The exchanges that offer market depth."""
        return [from_wire(DepthExchange, d) for d in self._core.depth_exchanges(True)]

    def ticks(
        self,
        contract: Contract,
        kind: TickKind,
        *,
        ignore_size: bool = False,
        history_ticks: int = 0,
    ) -> TickStream:
        """Stream every trade, quote or midpoint change of ``contract``, as
        TWS sends them, after the last ``history_ticks`` (0 to 1000) ticks
        before now. ``ignore_size`` leaves out bid/ask ticks that change
        only the size."""
        return TickStream(
            self._core.ticks(
                wire(contract), TickKind(kind).value, ignore_size, history_ticks
            )
        )

    def bars(
        self,
        contract: Contract,
        *,
        what_to_show: WhatToShow = WhatToShow.TRADES,
        use_rth: bool = False,
        options: Sequence[TagValue] = (),
    ) -> BarStream:
        """Stream five-second bars of ``contract``: ``TRADES``, ``MIDPOINT``,
        ``BID`` or ``ASK``."""
        return BarStream(
            self._core.bars(
                wire(contract), WhatToShow(what_to_show).value, use_rth, wire(options)
            )
        )

    def implied_volatility(
        self,
        option: Contract,
        option_price: float,
        underlying_price: float,
        *,
        options: Sequence[TagValue] = (),
    ) -> Greeks:
        """The implied volatility and greeks of ``option`` at ``option_price``
        when the underlying is at ``underlying_price``."""
        return from_wire(
            Greeks,
            self._core.implied_volatility(
                wire(option), option_price, underlying_price, wire(options), True
            ),
        )

    def option_price(
        self,
        option: Contract,
        volatility: float,
        underlying_price: float,
        *,
        options: Sequence[TagValue] = (),
    ) -> Greeks:
        """The price and greeks of ``option`` at ``volatility`` when the
        underlying is at ``underlying_price``."""
        return from_wire(
            Greeks,
            self._core.option_price(
                wire(option), volatility, underlying_price, wire(options), True
            ),
        )


class AsyncMarket:
    """Market data: ``client.market``. The streams cancel their
    subscription when they close."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    async def quote(self, contract: Contract) -> Quote:
        """One snapshot of ``contract``'s quote. A TWS error (for example 354,
        no market data subscription) raises ``RequestError``."""
        return from_wire(Quote, await self._core.quote(wire(contract), False))

    async def quote_with(
        self,
        contract: Contract,
        *,
        regulatory: bool = False,
        options: Sequence[TagValue] = (),
    ) -> Quote:
        """One snapshot of ``contract``'s quote, like ``quote``. A
        ``regulatory`` snapshot is the NBBO of a US stock or option from
        every exchange, for a login without the streaming subscription:
        IB charges 0.01 USD for each one, allows one a minute, and has none
        for paper accounts. ``options`` are TWS's ``mktDataOptions``."""
        return from_wire(
            Quote,
            await self._core.quote_with(
                wire(contract), regulatory, wire(options), False
            ),
        )

    def stream(
        self,
        contract: Contract,
        *,
        generic_ticks: Sequence[GenericTick] = (),
        generic_only: bool = False,
        options: Sequence[TagValue] = (),
    ) -> AsyncQuoteStream:
        """Stream ``contract``'s quote: ``async for`` gives the quote after
        each change. ``generic_ticks`` adds extra data, such as option
        volume; ``generic_only`` sends only that data, without bid, ask and
        last. ``options`` are TWS's ``mktDataOptions``. One contract has one
        open stream at a time."""
        ticks = [GenericTick(t).value for t in generic_ticks]
        return AsyncQuoteStream(
            self._core.stream(wire(contract), ticks, generic_only, wire(options))
        )

    def set_data(self, market_data: MarketData) -> None:
        """Which market data TWS sends from now on."""
        self._core.set_data(MarketData(market_data).value)

    def depth(
        self,
        contract: Contract,
        *,
        rows: int = 5,
        smart: bool = False,
        options: Sequence[TagValue] = (),
    ) -> AsyncDepthStream:
        """Stream ``contract``'s order book, ``rows`` levels on each side.
        ``smart`` aggregates the depth of every exchange that SMART routes
        to."""
        return AsyncDepthStream(
            self._core.depth(wire(contract), rows, smart, wire(options))
        )

    async def depth_exchanges(self) -> list[DepthExchange]:
        """The exchanges that offer market depth."""
        return [
            from_wire(DepthExchange, d) for d in await self._core.depth_exchanges(False)
        ]

    def ticks(
        self,
        contract: Contract,
        kind: TickKind,
        *,
        ignore_size: bool = False,
        history_ticks: int = 0,
    ) -> AsyncTickStream:
        """Stream every trade, quote or midpoint change of ``contract``, as
        TWS sends them, after the last ``history_ticks`` (0 to 1000) ticks
        before now. ``ignore_size`` leaves out bid/ask ticks that change
        only the size."""
        return AsyncTickStream(
            self._core.ticks(
                wire(contract), TickKind(kind).value, ignore_size, history_ticks
            )
        )

    def bars(
        self,
        contract: Contract,
        *,
        what_to_show: WhatToShow = WhatToShow.TRADES,
        use_rth: bool = False,
        options: Sequence[TagValue] = (),
    ) -> AsyncBarStream:
        """Stream five-second bars of ``contract``: ``TRADES``, ``MIDPOINT``,
        ``BID`` or ``ASK``."""
        return AsyncBarStream(
            self._core.bars(
                wire(contract), WhatToShow(what_to_show).value, use_rth, wire(options)
            )
        )

    async def implied_volatility(
        self,
        option: Contract,
        option_price: float,
        underlying_price: float,
        *,
        options: Sequence[TagValue] = (),
    ) -> Greeks:
        """The implied volatility and greeks of ``option`` at ``option_price``
        when the underlying is at ``underlying_price``."""
        return from_wire(
            Greeks,
            await self._core.implied_volatility(
                wire(option), option_price, underlying_price, wire(options), False
            ),
        )

    async def option_price(
        self,
        option: Contract,
        volatility: float,
        underlying_price: float,
        *,
        options: Sequence[TagValue] = (),
    ) -> Greeks:
        """The price and greeks of ``option`` at ``volatility`` when the
        underlying is at ``underlying_price``."""
        return from_wire(
            Greeks,
            await self._core.option_price(
                wire(option), volatility, underlying_price, wire(options), False
            ),
        )


# ---- history -------------------------------------------------------------------


class History:
    """Historical data: ``client.history``. Times are aware datetimes."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def bars(
        self,
        contract: Contract,
        period: Period,
        bar_size: BarSize,
        *,
        what_to_show: WhatToShow = WhatToShow.TRADES,
        end: dt.datetime | None = None,
        use_rth: bool = False,
        options: Sequence[TagValue] = (),
    ) -> list[Bar]:
        """Bars of ``contract`` over ``period`` up to ``end`` (``None``:
        now); ``use_rth`` keeps regular trading hours only."""
        return [
            from_wire(Bar, b)
            for b in self._core.history_bars(
                wire(contract),
                wire(period),
                BarSize(bar_size).value,
                WhatToShow(what_to_show).value,
                wire(end),
                use_rth,
                wire(options),
                True,
            )
        ]

    def stream(
        self,
        contract: Contract,
        period: Period,
        bar_size: BarSize,
        *,
        what_to_show: WhatToShow = WhatToShow.TRADES,
        use_rth: bool = False,
        options: Sequence[TagValue] = (),
    ) -> BarStream:
        """Bars of ``contract`` over ``period`` up to now, then kept up to
        date: the bars, then each update. TWS updates the current bar until
        it closes, so a bar with the time of the one before replaces it."""
        return BarStream(
            self._core.history_stream(
                wire(contract),
                wire(period),
                BarSize(bar_size).value,
                WhatToShow(what_to_show).value,
                use_rth,
                wire(options),
            )
        )

    def schedule(
        self,
        contract: Contract,
        period: Period,
        *,
        end: dt.datetime | None = None,
        use_rth: bool = False,
    ) -> Schedule:
        """The trading sessions of ``contract`` over ``period`` up to
        ``end`` (``None``: now)."""
        return from_wire(
            Schedule,
            self._core.schedule(wire(contract), wire(period), wire(end), use_rth, True),
        )

    def ticks(
        self,
        contract: Contract,
        what_to_show: WhatToShow,
        *,
        start: dt.datetime | None = None,
        end: dt.datetime | None = None,
        count: int = 1000,
        use_rth: bool = False,
        ignore_size: bool = False,
        options: Sequence[TagValue] = (),
    ) -> list[Tick]:
        """Up to ``count`` (1 to 1000) ticks of ``contract``, oldest first:
        trades (``TRADES``), quotes (``BID_ASK``) or midpoints
        (``MIDPOINT``). Give ``start`` for the ticks from then on, or
        ``end`` (``None``: now) for the ticks before it, not both."""
        ticks: list[Tick] = [
            decode(Tick, t)
            for t in self._core.history_ticks(
                wire(contract),
                WhatToShow(what_to_show).value,
                wire(start),
                wire(end),
                count,
                use_rth,
                ignore_size,
                wire(options),
                True,
            )
        ]
        return ticks

    def earliest(
        self,
        contract: Contract,
        *,
        what_to_show: WhatToShow = WhatToShow.TRADES,
        use_rth: bool = False,
    ) -> dt.datetime:
        """The time of the earliest data that IB has for ``contract``."""
        return decode(
            dt.datetime,
            self._core.earliest(
                wire(contract), WhatToShow(what_to_show).value, use_rth, True
            ),
        )

    def histogram(
        self, contract: Contract, period: Period, *, use_rth: bool = False
    ) -> list[HistogramData]:
        """How many trades ``contract`` had at each price over ``period``
        (days or longer), ending now."""
        return [
            from_wire(HistogramData, h)
            for h in self._core.histogram(wire(contract), wire(period), use_rth, True)
        ]


class AsyncHistory:
    """Historical data: ``client.history``. Times are aware datetimes."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    async def bars(
        self,
        contract: Contract,
        period: Period,
        bar_size: BarSize,
        *,
        what_to_show: WhatToShow = WhatToShow.TRADES,
        end: dt.datetime | None = None,
        use_rth: bool = False,
        options: Sequence[TagValue] = (),
    ) -> list[Bar]:
        """Bars of ``contract`` over ``period`` up to ``end`` (``None``:
        now); ``use_rth`` keeps regular trading hours only."""
        return [
            from_wire(Bar, b)
            for b in await self._core.history_bars(
                wire(contract),
                wire(period),
                BarSize(bar_size).value,
                WhatToShow(what_to_show).value,
                wire(end),
                use_rth,
                wire(options),
                False,
            )
        ]

    def stream(
        self,
        contract: Contract,
        period: Period,
        bar_size: BarSize,
        *,
        what_to_show: WhatToShow = WhatToShow.TRADES,
        use_rth: bool = False,
        options: Sequence[TagValue] = (),
    ) -> AsyncBarStream:
        """Bars of ``contract`` over ``period`` up to now, then kept up to
        date: the bars, then each update. TWS updates the current bar until
        it closes, so a bar with the time of the one before replaces it."""
        return AsyncBarStream(
            self._core.history_stream(
                wire(contract),
                wire(period),
                BarSize(bar_size).value,
                WhatToShow(what_to_show).value,
                use_rth,
                wire(options),
            )
        )

    async def schedule(
        self,
        contract: Contract,
        period: Period,
        *,
        end: dt.datetime | None = None,
        use_rth: bool = False,
    ) -> Schedule:
        """The trading sessions of ``contract`` over ``period`` up to
        ``end`` (``None``: now)."""
        return from_wire(
            Schedule,
            await self._core.schedule(
                wire(contract), wire(period), wire(end), use_rth, False
            ),
        )

    async def ticks(
        self,
        contract: Contract,
        what_to_show: WhatToShow,
        *,
        start: dt.datetime | None = None,
        end: dt.datetime | None = None,
        count: int = 1000,
        use_rth: bool = False,
        ignore_size: bool = False,
        options: Sequence[TagValue] = (),
    ) -> list[Tick]:
        """Up to ``count`` (1 to 1000) ticks of ``contract``, oldest first:
        trades (``TRADES``), quotes (``BID_ASK``) or midpoints
        (``MIDPOINT``). Give ``start`` for the ticks from then on, or
        ``end`` (``None``: now) for the ticks before it, not both."""
        ticks: list[Tick] = [
            decode(Tick, t)
            for t in await self._core.history_ticks(
                wire(contract),
                WhatToShow(what_to_show).value,
                wire(start),
                wire(end),
                count,
                use_rth,
                ignore_size,
                wire(options),
                False,
            )
        ]
        return ticks

    async def earliest(
        self,
        contract: Contract,
        *,
        what_to_show: WhatToShow = WhatToShow.TRADES,
        use_rth: bool = False,
    ) -> dt.datetime:
        """The time of the earliest data that IB has for ``contract``."""
        return decode(
            dt.datetime,
            await self._core.earliest(
                wire(contract), WhatToShow(what_to_show).value, use_rth, False
            ),
        )

    async def histogram(
        self, contract: Contract, period: Period, *, use_rth: bool = False
    ) -> list[HistogramData]:
        """How many trades ``contract`` had at each price over ``period``
        (days or longer), ending now."""
        return [
            from_wire(HistogramData, h)
            for h in await self._core.histogram(
                wire(contract), wire(period), use_rth, False
            )
        ]


# ---- orders --------------------------------------------------------------------


class Orders:
    """Orders: ``client.orders``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def place(self, contract: Contract, order: Order) -> Trade:
        """Send a new order. The returned ``Trade`` follows it until it is
        done."""
        return Trade(self._core.place(wire(contract), wire(order)))

    def open(self) -> list[Trade]:
        """The orders of this client that are not done."""
        return [Trade(t) for t in self._core.open_trades()]

    def bound(self) -> OrderBoundStream:
        """Stream each order that TWS binds to an API order id, for example
        an order placed in TWS after ``bind_manual_orders``."""
        return OrderBoundStream(self._core.order_bound())

    def cancel_all(self) -> None:
        """Cancel every open order of every client and of TWS."""
        self._core.cancel_all()

    def cancel_all_with(
        self,
        *,
        manual_time: dt.datetime | None = None,
        ext_operator: str | None = None,
        manual: bool | None = None,
    ) -> None:
        """``cancel_all`` with the fields that TWS takes for manual orders
        and CME tagging: when a broker entered the cancel by hand, the
        operator, and whether the cancel is manual (CME Rule 576)."""
        self._core.cancel_all_with(_cancel_options(manual_time, ext_operator, manual))

    def all_open(self) -> list[Trade]:
        """The open orders of every client of this TWS and of TWS itself.
        Only the client that placed an order can modify or cancel it."""
        return [Trade(t) for t in self._core.all_open(True)]

    def bind_manual_orders(self, bind: bool = True) -> None:
        """Bind orders placed in TWS from now on to this client, so that
        ``open()`` has them (``bind=False`` stops it). Only client id 0 can."""
        self._core.bind_manual_orders(bind)

    def completed(self, api_only: bool = False) -> list[CompletedOrder]:
        """The orders that are done, as TWS keeps them; ``api_only`` leaves
        out the orders placed in TWS."""
        return [
            from_wire(CompletedOrder, o) for o in self._core.completed(api_only, True)
        ]

    def executions(self, filter: ExecutionFilter | None = None) -> list[Fill]:
        """The executions of today (and of the last days, with
        ``last_days``) that match ``filter`` (``None``: all), with their
        commissions."""
        fills: list[FillWire] = self._core.executions(
            wire(filter or ExecutionFilter()), True
        )
        return [fill_from_wire(f) for f in fills]

    def exercise(
        self,
        contract: Contract,
        action: ExerciseAction,
        quantity: int,
        *,
        account: str | None = None,
        override_rules: bool = False,
        manual_time: dt.datetime | None = None,
        customer_account: str | None = None,
        professional_customer: bool = False,
    ) -> None:
        """Exercise ``quantity`` options of ``contract``, or let them lapse.
        ``account`` is the account of the position (``None``: the only
        one, or TWS's default); ``override_rules`` acts against IB's
        automatic exercise rules; ``manual_time`` is when a broker entered
        the exercise by hand; ``customer_account`` and
        ``professional_customer`` are for an introducing broker's customer.
        TWS reports the result as an order of this client."""
        options: ExerciseOptionsWire = {
            'account': account,
            'overrideRules': override_rules,
            'manualTime': wire(manual_time),
            'customerAccount': customer_account,
            'professionalCustomer': professional_customer,
        }
        self._core.exercise(
            wire(contract), ExerciseAction(action).value, quantity, options
        )

    def soft_dollar_tiers(self) -> list[SoftDollarTier]:
        """The soft dollar tiers of the account."""
        return [
            from_wire(SoftDollarTier, t) for t in self._core.soft_dollar_tiers(True)
        ]

    def preview(self, contract: Contract, order: Order) -> OrderPreview:
        """The margin and commission that ``order`` would have, without
        placing it (TWS's what-if order)."""
        return from_wire(
            OrderPreview, self._core.preview(wire(contract), wire(order), True)
        )


class AsyncOrders:
    """Orders: ``client.orders``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def place(self, contract: Contract, order: Order) -> AsyncTrade:
        """Send a new order. The returned ``AsyncTrade`` follows it until it
        is done."""
        return AsyncTrade(self._core.place(wire(contract), wire(order)))

    def open(self) -> list[AsyncTrade]:
        """The orders of this client that are not done."""
        return [AsyncTrade(t) for t in self._core.open_trades()]

    def bound(self) -> AsyncOrderBoundStream:
        """Stream each order that TWS binds to an API order id, for example
        an order placed in TWS after ``bind_manual_orders``."""
        return AsyncOrderBoundStream(self._core.order_bound())

    def cancel_all(self) -> None:
        """Cancel every open order of every client and of TWS."""
        self._core.cancel_all()

    def cancel_all_with(
        self,
        *,
        manual_time: dt.datetime | None = None,
        ext_operator: str | None = None,
        manual: bool | None = None,
    ) -> None:
        """``cancel_all`` with the fields that TWS takes for manual orders
        and CME tagging: when a broker entered the cancel by hand, the
        operator, and whether the cancel is manual (CME Rule 576)."""
        self._core.cancel_all_with(_cancel_options(manual_time, ext_operator, manual))

    async def all_open(self) -> list[AsyncTrade]:
        """The open orders of every client of this TWS and of TWS itself.
        Only the client that placed an order can modify or cancel it."""
        return [AsyncTrade(t) for t in await self._core.all_open(False)]

    def bind_manual_orders(self, bind: bool = True) -> None:
        """Bind orders placed in TWS from now on to this client, so that
        ``open()`` has them (``bind=False`` stops it). Only client id 0 can."""
        self._core.bind_manual_orders(bind)

    async def completed(self, api_only: bool = False) -> list[CompletedOrder]:
        """The orders that are done, as TWS keeps them; ``api_only`` leaves
        out the orders placed in TWS."""
        return [
            from_wire(CompletedOrder, o)
            for o in await self._core.completed(api_only, False)
        ]

    async def executions(self, filter: ExecutionFilter | None = None) -> list[Fill]:
        """The executions of today (and of the last days, with
        ``last_days``) that match ``filter`` (``None``: all), with their
        commissions."""
        fills: list[FillWire] = await self._core.executions(
            wire(filter or ExecutionFilter()), False
        )
        return [fill_from_wire(f) for f in fills]

    def exercise(
        self,
        contract: Contract,
        action: ExerciseAction,
        quantity: int,
        *,
        account: str | None = None,
        override_rules: bool = False,
        manual_time: dt.datetime | None = None,
        customer_account: str | None = None,
        professional_customer: bool = False,
    ) -> None:
        """Exercise ``quantity`` options of ``contract``, or let them lapse.
        ``account`` is the account of the position (``None``: the only
        one, or TWS's default); ``override_rules`` acts against IB's
        automatic exercise rules; ``manual_time`` is when a broker entered
        the exercise by hand; ``customer_account`` and
        ``professional_customer`` are for an introducing broker's customer.
        TWS reports the result as an order of this client."""
        options: ExerciseOptionsWire = {
            'account': account,
            'overrideRules': override_rules,
            'manualTime': wire(manual_time),
            'customerAccount': customer_account,
            'professionalCustomer': professional_customer,
        }
        self._core.exercise(
            wire(contract), ExerciseAction(action).value, quantity, options
        )

    async def soft_dollar_tiers(self) -> list[SoftDollarTier]:
        """The soft dollar tiers of the account."""
        return [
            from_wire(SoftDollarTier, t)
            for t in await self._core.soft_dollar_tiers(False)
        ]

    async def preview(self, contract: Contract, order: Order) -> OrderPreview:
        """The margin and commission that ``order`` would have, without
        placing it (TWS's what-if order)."""
        return from_wire(
            OrderPreview,
            await self._core.preview(wire(contract), wire(order), False),
        )


def _modified(order: Order, changes: Mapping[str, object]) -> dict[str, Any]:
    """The wire fields that ``changes`` (the keyword arguments of
    ``Trade.modify``) set on ``order``; ``None`` (not set) is sent as null.
    Rust applies them to the order as last sent."""
    fields = sorted(f.name for f in dataclasses.fields(Order))
    unknown = sorted(changes.keys() - set(fields))
    if unknown or not changes:
        got = f'the unknown name(s) {", ".join(unknown)}' if unknown else 'no changes'
        raise InvalidArgumentError(
            f'modify() got {got}; pass fields of ibkit.Order as keywords, for '
            f'example trade.modify(limit_price=149.5). The fields are: {", ".join(fields)}'
        )
    keys = {name: key for name, key, _, _ in _layout(Order)}
    changed: dict[str, Any] = wire(dataclasses.replace(order, **changes))
    return {keys[name]: changed.get(keys[name]) for name in changes}


def _cancel_options(
    manual_time: dt.datetime | None, ext_operator: str | None, manual: bool | None
) -> CancelOptionsWire:
    return {
        'manualTime': wire(manual_time),
        'extOperator': ext_operator,
        'manual': manual,
    }


class Trade:
    """A placed order; made by ``client.orders.place``. Its fields are read
    from the connection on access, so they are always current."""

    def __init__(self, core: _ibkit.SdkTradeCore) -> None:
        self._core: _ibkit.SdkTradeCore = core

    def __repr__(self) -> str:
        return f'Trade(order_id={self.order_id}, status={self.status!s})'

    @property
    def order_id(self) -> int:
        return self._core.order_id()

    @property
    def contract(self) -> Contract:
        return from_wire(Contract, self._core.contract())

    @property
    def order(self) -> Order:
        """The order as last sent."""
        return from_wire(Order, self._core.order())

    @property
    def status(self) -> TradeStatus:
        wire_status: TradeStatusWire = self._core.status()
        return TradeStatus(wire_status)

    @property
    def filled(self) -> float:
        return self._core.filled()

    @property
    def remaining(self) -> float:
        return self._core.remaining()

    @property
    def avg_fill_price(self) -> float | None:
        """The average price of the fills so far."""
        return self._core.avg_fill_price()

    @property
    def fills(self) -> list[Fill]:
        fills: list[FillWire] = self._core.fills()
        return [fill_from_wire(f) for f in fills]

    @property
    def order_state(self) -> OrderState | None:
        """The state TWS sent with the latest open order message: the
        commission and margin estimates, the allocations and the reasons
        of a rejection; ``None`` until TWS sends one."""
        state: Mapping[str, object] | None = self._core.order_state()
        return None if state is None else from_wire(OrderState, state)

    @property
    def last_fill_price(self) -> float | None:
        """The price of the last fill."""
        return self._core.last_fill_price()

    @property
    def why_held(self) -> str | None:
        """Why TWS holds the order, for example ``'locate'`` while it
        locates shares to short."""
        return self._core.why_held()

    @property
    def market_cap_price(self) -> float | None:
        """The price that TWS capped the order at."""
        return self._core.market_cap_price()

    @property
    def advanced_reject(self) -> str | None:
        """TWS's advanced reject JSON of a rejected order."""
        return self._core.advanced_reject()

    def wait(self, timeout: float | None = None) -> TradeStatus:
        """Wait until the order is done: ``FILLED``, ``CANCELLED`` or
        ``INACTIVE``. Raises ``OrderRejectedError`` when TWS rejected it and
        ``ibkit.errors.TimeoutError`` after ``timeout`` seconds."""
        wire_status: TradeStatusWire = self._core.wait(timeout, True)
        return TradeStatus(wire_status)

    def updates(self) -> Iterator[TradeUpdate]:
        """Every status change and fill since the order was placed (starting
        with ``PENDING_SUBMIT``), in order, then new ones as they arrive.
        Ends after the order is done; on a done order it gives the history
        and ends. The subscription starts at the first iteration."""
        core = self._core.updates()
        while True:
            update: TradeUpdateWire | None = core.next(True)
            if update is None:
                return
            yield update_from_wire(update)

    def modify(self, **changes: Unpack[OrderChanges]) -> None:
        """Send the order again with ``changes``: any fields of ``Order``,
        for example ``trade.modify(quantity=200, limit_price=149.5)``. A
        field set to ``None`` is sent as not set."""
        self._core.modify(_modified(self.order, changes))

    def cancel(self) -> None:
        """Ask TWS to cancel the order; ``wait`` then gives ``CANCELLED``,
        or ``FILLED`` when the order filled first."""
        self._core.cancel()

    def cancel_with(
        self,
        *,
        manual_time: dt.datetime | None = None,
        ext_operator: str | None = None,
        manual: bool | None = None,
    ) -> None:
        """``cancel`` with the fields that TWS takes for manual orders and
        CME tagging: when a broker entered the cancel by hand, the
        operator, and whether the cancel is manual (CME Rule 576)."""
        self._core.cancel_with(_cancel_options(manual_time, ext_operator, manual))


class AsyncTrade:
    """A placed order; made by ``client.orders.place``. Its fields are read
    from the connection on access, so they are always current."""

    def __init__(self, core: _ibkit.SdkTradeCore) -> None:
        self._core: _ibkit.SdkTradeCore = core

    def __repr__(self) -> str:
        return f'AsyncTrade(order_id={self.order_id}, status={self.status!s})'

    @property
    def order_id(self) -> int:
        return self._core.order_id()

    @property
    def contract(self) -> Contract:
        return from_wire(Contract, self._core.contract())

    @property
    def order(self) -> Order:
        """The order as last sent."""
        return from_wire(Order, self._core.order())

    @property
    def status(self) -> TradeStatus:
        wire_status: TradeStatusWire = self._core.status()
        return TradeStatus(wire_status)

    @property
    def filled(self) -> float:
        return self._core.filled()

    @property
    def remaining(self) -> float:
        return self._core.remaining()

    @property
    def avg_fill_price(self) -> float | None:
        """The average price of the fills so far."""
        return self._core.avg_fill_price()

    @property
    def fills(self) -> list[Fill]:
        fills: list[FillWire] = self._core.fills()
        return [fill_from_wire(f) for f in fills]

    @property
    def order_state(self) -> OrderState | None:
        """The state TWS sent with the latest open order message: the
        commission and margin estimates, the allocations and the reasons
        of a rejection; ``None`` until TWS sends one."""
        state: Mapping[str, object] | None = self._core.order_state()
        return None if state is None else from_wire(OrderState, state)

    @property
    def last_fill_price(self) -> float | None:
        """The price of the last fill."""
        return self._core.last_fill_price()

    @property
    def why_held(self) -> str | None:
        """Why TWS holds the order, for example ``'locate'`` while it
        locates shares to short."""
        return self._core.why_held()

    @property
    def market_cap_price(self) -> float | None:
        """The price that TWS capped the order at."""
        return self._core.market_cap_price()

    @property
    def advanced_reject(self) -> str | None:
        """TWS's advanced reject JSON of a rejected order."""
        return self._core.advanced_reject()

    async def wait(self, timeout: float | None = None) -> TradeStatus:
        """Wait until the order is done: ``FILLED``, ``CANCELLED`` or
        ``INACTIVE``. Raises ``OrderRejectedError`` when TWS rejected it and
        ``ibkit.errors.TimeoutError`` after ``timeout`` seconds."""
        wire_status: TradeStatusWire = await self._core.wait(timeout, False)
        return TradeStatus(wire_status)

    async def updates(self) -> AsyncIterator[TradeUpdate]:
        """Every status change and fill since the order was placed (starting
        with ``PENDING_SUBMIT``), in order, then new ones as they arrive.
        Ends after the order is done; on a done order it gives the history
        and ends. The subscription starts at the first iteration."""
        core = self._core.updates()
        while True:
            update: TradeUpdateWire | None = await core.next(False)
            if update is None:
                return
            yield update_from_wire(update)

    def modify(self, **changes: Unpack[OrderChanges]) -> None:
        """Send the order again with ``changes``: any fields of ``Order``,
        for example ``trade.modify(quantity=200, limit_price=149.5)``. A
        field set to ``None`` is sent as not set."""
        self._core.modify(_modified(self.order, changes))

    def cancel(self) -> None:
        """Ask TWS to cancel the order; ``wait`` then gives ``CANCELLED``,
        or ``FILLED`` when the order filled first."""
        self._core.cancel()

    def cancel_with(
        self,
        *,
        manual_time: dt.datetime | None = None,
        ext_operator: str | None = None,
        manual: bool | None = None,
    ) -> None:
        """``cancel`` with the fields that TWS takes for manual orders and
        CME tagging: when a broker entered the cancel by hand, the
        operator, and whether the cancel is manual (CME Rule 576)."""
        self._core.cancel_with(_cancel_options(manual_time, ext_operator, manual))


# ---- account -------------------------------------------------------------------


class Account:
    """Account values, positions and P&L: ``client.account``. Every call
    asks TWS. An empty ``account`` is the ``account`` of ``connect``, or
    the only account of the login."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def summary(
        self, group: str | None = None, tags: Sequence[AccountTag] = ()
    ) -> list[AccountValue]:
        """The account summary of the accounts in ``group`` (``None``:
        every account of the login; or an advisor group) for ``tags``
        (empty: every tag except the ledgers)."""
        names = [AccountTag(t).value for t in tags]
        return [
            from_wire(AccountValue, v) for v in self._core.summary(group, names, True)
        ]

    def values(self, account: str = '') -> AccountSnapshot:
        """The values and the portfolio of ``account``. TWS sends these for
        one account per connection, so this ends the account updates of a
        compat ``IB`` on the same connection."""
        return from_wire(AccountSnapshot, self._core.account_values(account, True))

    def model_values(
        self, account: str, model_code: str, *, ledger_and_nlv: bool = False
    ) -> list[AccountValue]:
        """The values of ``account`` in the advisor model ``model_code``. An
        empty ``account`` gives the model's values of every account.
        ``ledger_and_nlv`` gives only the ledger and the net liquidation
        value."""
        return [
            from_wire(AccountValue, v)
            for v in self._core.model_values(account, model_code, ledger_and_nlv, True)
        ]

    def summary_stream(
        self, group: str | None = None, tags: Sequence[AccountTag] = ()
    ) -> AccountValueStream:
        """Stream the account summary of ``summary``: the values now, then
        each one that changes. TWS allows two summary streams at a time."""
        names = [AccountTag(t).value for t in tags]
        return AccountValueStream(self._core.summary_stream(group, names))

    def model_values_stream(
        self, account: str, model_code: str, *, ledger_and_nlv: bool = False
    ) -> AccountValueStream:
        """Stream the values of ``model_values``: the values now, then each
        one that changes."""
        return AccountValueStream(
            self._core.model_values_stream(account, model_code, ledger_and_nlv)
        )

    def updates(self, account: str = '') -> AccountUpdateStream:
        """Stream the values and the portfolio of ``account``: the values
        now, then each change. TWS has one such subscription per
        connection: a second stream, or ``values`` while this one is open,
        raises ``InvalidArgumentError``."""
        return AccountUpdateStream(self._core.account_updates(account))

    def positions_stream(self) -> PositionStream:
        """Stream the positions of every account of the login: the
        positions now, then each change. TWS has one such subscription per
        connection: a second stream, or ``positions`` while this one is
        open, raises ``InvalidArgumentError``."""
        return PositionStream(self._core.positions_stream())

    def model_positions_stream(
        self, account: str, model_code: str
    ) -> ModelPositionStream:
        """Stream the positions of ``model_positions``: the positions now,
        then each one that changes."""
        return ModelPositionStream(
            self._core.model_positions_stream(account, model_code)
        )

    def positions(self) -> list[Position]:
        """The positions of every account of the login."""
        return [from_wire(Position, p) for p in self._core.positions(True)]

    def model_positions(self, account: str, model_code: str) -> list[Position]:
        """The positions of ``account`` in the advisor model ``model_code``.
        An empty ``account`` gives the model's positions in every account."""
        return [
            from_wire(Position, p)
            for p in self._core.model_positions(account, model_code, True)
        ]

    def pnl(self, account: str = '', model_code: str = '') -> PnlStream:
        """Stream the P&L of ``account`` in ``model_code`` (empty for none)."""
        return PnlStream(self._core.pnl(account, model_code))

    def position_pnl(
        self, con_id: int, *, account: str = '', model_code: str = ''
    ) -> PnlStream:
        """Stream the P&L of the position in contract ``con_id``."""
        return PnlStream(self._core.position_pnl(account, model_code, con_id))

    def family_codes(self) -> list[FamilyCode]:
        """The family code of each account of the login."""
        return [from_wire(FamilyCode, c) for c in self._core.family_codes(True)]


class AsyncAccount:
    """Account values, positions and P&L: ``client.account``. Every call
    asks TWS. An empty ``account`` is the ``account`` of ``connect``, or
    the only account of the login."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    async def summary(
        self, group: str | None = None, tags: Sequence[AccountTag] = ()
    ) -> list[AccountValue]:
        """The account summary of the accounts in ``group`` (``None``:
        every account of the login; or an advisor group) for ``tags``
        (empty: every tag except the ledgers)."""
        names = [AccountTag(t).value for t in tags]
        return [
            from_wire(AccountValue, v)
            for v in await self._core.summary(group, names, False)
        ]

    async def values(self, account: str = '') -> AccountSnapshot:
        """The values and the portfolio of ``account``. TWS sends these for
        one account per connection, so this ends the account updates of a
        compat ``IB`` on the same connection."""
        return from_wire(
            AccountSnapshot, await self._core.account_values(account, False)
        )

    async def model_values(
        self, account: str, model_code: str, *, ledger_and_nlv: bool = False
    ) -> list[AccountValue]:
        """The values of ``account`` in the advisor model ``model_code``. An
        empty ``account`` gives the model's values of every account.
        ``ledger_and_nlv`` gives only the ledger and the net liquidation
        value."""
        return [
            from_wire(AccountValue, v)
            for v in await self._core.model_values(
                account, model_code, ledger_and_nlv, False
            )
        ]

    def summary_stream(
        self, group: str | None = None, tags: Sequence[AccountTag] = ()
    ) -> AsyncAccountValueStream:
        """Stream the account summary of ``summary``: the values now, then
        each one that changes. TWS allows two summary streams at a time."""
        names = [AccountTag(t).value for t in tags]
        return AsyncAccountValueStream(self._core.summary_stream(group, names))

    def model_values_stream(
        self, account: str, model_code: str, *, ledger_and_nlv: bool = False
    ) -> AsyncAccountValueStream:
        """Stream the values of ``model_values``: the values now, then each
        one that changes."""
        return AsyncAccountValueStream(
            self._core.model_values_stream(account, model_code, ledger_and_nlv)
        )

    def updates(self, account: str = '') -> AsyncAccountUpdateStream:
        """Stream the values and the portfolio of ``account``: the values
        now, then each change. TWS has one such subscription per
        connection: a second stream, or ``values`` while this one is open,
        raises ``InvalidArgumentError``."""
        return AsyncAccountUpdateStream(self._core.account_updates(account))

    def positions_stream(self) -> AsyncPositionStream:
        """Stream the positions of every account of the login: the
        positions now, then each change. TWS has one such subscription per
        connection: a second stream, or ``positions`` while this one is
        open, raises ``InvalidArgumentError``."""
        return AsyncPositionStream(self._core.positions_stream())

    def model_positions_stream(
        self, account: str, model_code: str
    ) -> AsyncModelPositionStream:
        """Stream the positions of ``model_positions``: the positions now,
        then each one that changes."""
        return AsyncModelPositionStream(
            self._core.model_positions_stream(account, model_code)
        )

    async def positions(self) -> list[Position]:
        """The positions of every account of the login."""
        return [from_wire(Position, p) for p in await self._core.positions(False)]

    async def model_positions(self, account: str, model_code: str) -> list[Position]:
        """The positions of ``account`` in the advisor model ``model_code``.
        An empty ``account`` gives the model's positions in every account."""
        return [
            from_wire(Position, p)
            for p in await self._core.model_positions(account, model_code, False)
        ]

    def pnl(self, account: str = '', model_code: str = '') -> AsyncPnlStream:
        """Stream the P&L of ``account`` in ``model_code`` (empty for none)."""
        return AsyncPnlStream(self._core.pnl(account, model_code))

    def position_pnl(
        self, con_id: int, *, account: str = '', model_code: str = ''
    ) -> AsyncPnlStream:
        """Stream the P&L of the position in contract ``con_id``."""
        return AsyncPnlStream(self._core.position_pnl(account, model_code, con_id))

    async def family_codes(self) -> list[FamilyCode]:
        """The family code of each account of the login."""
        return [from_wire(FamilyCode, c) for c in await self._core.family_codes(False)]


# ---- advisor -------------------------------------------------------------------


class Advisor:
    """The financial advisor configuration of an advisor login, as TWS's
    XML: ``client.advisor``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def read(self, data: AdvisorData) -> str:
        """The XML of ``data``."""
        return self._core.advisor_read(AdvisorData(data).value, True)

    def replace(self, data: AdvisorData, xml: str) -> str:
        """Replace ``data`` with ``xml`` (in the format of ``read``) and wait
        until TWS has applied it; returns TWS's confirmation text."""
        return self._core.advisor_replace(AdvisorData(data).value, xml, True)


class AsyncAdvisor:
    """The financial advisor configuration of an advisor login, as TWS's
    XML: ``client.advisor``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    async def read(self, data: AdvisorData) -> str:
        """The XML of ``data``."""
        return await self._core.advisor_read(AdvisorData(data).value, False)

    async def replace(self, data: AdvisorData, xml: str) -> str:
        """Replace ``data`` with ``xml`` (in the format of ``read``) and wait
        until TWS has applied it; returns TWS's confirmation text."""
        return await self._core.advisor_replace(AdvisorData(data).value, xml, False)


# ---- scanner -------------------------------------------------------------------


class Scanner:
    """Market scanners: ``client.scanner``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def parameters(self) -> str:
        """The XML document of every instrument, location, scan code and
        filter that TWS knows (megabytes)."""
        return self._core.scanner_parameters(True)

    def scan(self, subscription: ScannerSubscription) -> list[ScanResult]:
        """The current result set of ``subscription``."""
        return [
            from_wire(ScanResult, r) for r in self._core.scan(wire(subscription), True)
        ]

    def stream(self, subscription: ScannerSubscription) -> ScanStream:
        """Stream the result sets of ``subscription``."""
        return ScanStream(self._core.scan_stream(wire(subscription)))


class AsyncScanner:
    """Market scanners: ``client.scanner``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    async def parameters(self) -> str:
        """The XML document of every instrument, location, scan code and
        filter that TWS knows (megabytes)."""
        return await self._core.scanner_parameters(False)

    async def scan(self, subscription: ScannerSubscription) -> list[ScanResult]:
        """The current result set of ``subscription``."""
        return [
            from_wire(ScanResult, r)
            for r in await self._core.scan(wire(subscription), False)
        ]

    def stream(self, subscription: ScannerSubscription) -> AsyncScanStream:
        """Stream the result sets of ``subscription``."""
        return AsyncScanStream(self._core.scan_stream(wire(subscription)))


# ---- news ----------------------------------------------------------------------


class News:
    """News providers, articles, headlines and IB's bulletins:
    ``client.news``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def providers(self) -> list[NewsProvider]:
        """The news providers this login subscribes to."""
        return [from_wire(NewsProvider, p) for p in self._core.news_providers(True)]

    def article(
        self, provider: str, article_id: str, *, options: Sequence[TagValue] = ()
    ) -> NewsArticle:
        """The article ``article_id`` of ``provider`` (a code such as
        ``'BRFG'``): a ``TextArticle`` or a ``BinaryArticle``. ``options``
        are TWS's ``newsArticleOptions``."""
        article: NewsArticle = decode(
            NewsArticle,
            self._core.news_article(provider, article_id, wire(options), True),
        )
        return article

    def headlines(
        self,
        con_id: int,
        providers: Sequence[str],
        *,
        start: dt.datetime | None = None,
        end: dt.datetime | None = None,
        max: int = 10,
        options: Sequence[TagValue] = (),
    ) -> list[NewsHeadline]:
        """The headlines about contract ``con_id`` from ``providers``,
        newest first, at most ``max`` (up to 300), between ``start`` and
        ``end`` (``None`` leaves that end open). ``options`` are TWS's
        ``historicalNewsOptions``."""
        return [
            from_wire(NewsHeadline, h)
            for h in self._core.headlines(
                con_id,
                list(providers),
                wire(start),
                wire(end),
                max,
                wire(options),
                True,
            )
        ]

    def ticks(
        self, contract: Contract, *, provider: str | None = None
    ) -> NewsTickStream:
        """Stream the live headlines about ``contract`` from ``provider`` (a
        code such as ``'BRFG'``; ``None``: every provider of the login). It
        needs the API news subscription of the provider."""
        return NewsTickStream(self._core.news_ticks(wire(contract), provider))

    def bulletins(self, all: bool = False) -> BulletinStream:
        """Stream IB's news bulletins; with ``all``, TWS first sends the
        bulletins of today. One bulletin stream can be open at a time."""
        return BulletinStream(self._core.bulletins(all))


class AsyncNews:
    """News providers, articles, headlines and IB's bulletins:
    ``client.news``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    async def providers(self) -> list[NewsProvider]:
        """The news providers this login subscribes to."""
        return [
            from_wire(NewsProvider, p) for p in await self._core.news_providers(False)
        ]

    async def article(
        self, provider: str, article_id: str, *, options: Sequence[TagValue] = ()
    ) -> NewsArticle:
        """The article ``article_id`` of ``provider`` (a code such as
        ``'BRFG'``): a ``TextArticle`` or a ``BinaryArticle``. ``options``
        are TWS's ``newsArticleOptions``."""
        article: NewsArticle = decode(
            NewsArticle,
            await self._core.news_article(provider, article_id, wire(options), False),
        )
        return article

    async def headlines(
        self,
        con_id: int,
        providers: Sequence[str],
        *,
        start: dt.datetime | None = None,
        end: dt.datetime | None = None,
        max: int = 10,
        options: Sequence[TagValue] = (),
    ) -> list[NewsHeadline]:
        """The headlines about contract ``con_id`` from ``providers``,
        newest first, at most ``max`` (up to 300), between ``start`` and
        ``end`` (``None`` leaves that end open). ``options`` are TWS's
        ``historicalNewsOptions``."""
        return [
            from_wire(NewsHeadline, h)
            for h in await self._core.headlines(
                con_id,
                list(providers),
                wire(start),
                wire(end),
                max,
                wire(options),
                False,
            )
        ]

    def ticks(
        self, contract: Contract, *, provider: str | None = None
    ) -> AsyncNewsTickStream:
        """Stream the live headlines about ``contract`` from ``provider`` (a
        code such as ``'BRFG'``; ``None``: every provider of the login). It
        needs the API news subscription of the provider."""
        return AsyncNewsTickStream(self._core.news_ticks(wire(contract), provider))

    def bulletins(self, all: bool = False) -> AsyncBulletinStream:
        """Stream IB's news bulletins; with ``all``, TWS first sends the
        bulletins of today. One bulletin stream can be open at a time."""
        return AsyncBulletinStream(self._core.bulletins(all))


# ---- Wall Street Horizon -------------------------------------------------------


class Wsh:
    """Wall Street Horizon corporate events (earnings dates, dividends,
    ...), as IB's JSON: ``client.wsh``. It needs a WSH subscription."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def meta(self) -> Any:
        """The event types and filter fields that ``events`` takes."""
        return self._core.wsh_meta(True)

    def events(self, filter: WshFilter) -> list[Any]:
        """The events that ``filter`` selects, one JSON value per event."""
        return self._core.wsh_events(wire(filter), True)


class AsyncWsh:
    """Wall Street Horizon corporate events (earnings dates, dividends,
    ...), as IB's JSON: ``client.wsh``. It needs a WSH subscription."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    async def meta(self) -> Any:
        """The event types and filter fields that ``events`` takes."""
        return await self._core.wsh_meta(False)

    async def events(self, filter: WshFilter) -> list[Any]:
        """The events that ``filter`` selects, one JSON value per event."""
        return await self._core.wsh_events(wire(filter), False)


# ---- display groups ------------------------------------------------------------


class DisplayGroups:
    """TWS display groups, the colored groups that link TWS windows to one
    contract: ``client.display_groups``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    def list(self) -> builtins.list[int]:
        """The ids of the display groups (1 to 7), the most used first."""
        return self._core.display_groups(True)

    def subscribe(self, group_id: int) -> DisplayGroupStream:
        """Follow display group ``group_id``: its contract now, then each
        one the user picks in TWS."""
        return DisplayGroupStream(*self._core.subscribe_display_group(group_id))


class AsyncDisplayGroups:
    """TWS display groups, the colored groups that link TWS windows to one
    contract: ``client.display_groups``."""

    def __init__(self, core: _ibkit.SdkClientCore) -> None:
        self._core: _ibkit.SdkClientCore = core

    async def list(self) -> builtins.list[int]:
        """The ids of the display groups (1 to 7), the most used first."""
        return await self._core.display_groups(False)

    def subscribe(self, group_id: int) -> AsyncDisplayGroupStream:
        """Follow display group ``group_id``: its contract now, then each
        one the user picks in TWS."""
        return AsyncDisplayGroupStream(*self._core.subscribe_display_group(group_id))
