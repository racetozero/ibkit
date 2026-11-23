"""The FIX clients of ``ibkit.fix.connect`` (blocking) and
``ibkit.fix.connect_async`` (asyncio), in the shape of the TWS clients.
The async methods that wait for IB's FIX engine are coroutines: unlike the
TWS API, ``modify``, ``cancel``, ``pause`` and ``resume`` wait for IB's
answer, because IB can refuse them (``CancelRejectedError``)."""

from __future__ import annotations

import dataclasses
import os
from collections.abc import AsyncIterator, Callable, Generator, Iterator, Sequence
from types import TracebackType
from typing import Any, Generic, Self, TypedDict, TypeVar

from .. import _ibkit
from ..errors import InvalidArgumentError
from ..models import Contract as TwsContract
from ..models import TradeStatus, decode, from_wire, wire
from ._models import (
    Allocation,
    AllocationAck,
    Bulletin,
    Contract,
    ExecutionReport,
    ExerciseType,
    Extras,
    Fill,
    Leg,
    Message,
    OnBehalfOf,
    Order,
    Tls,
    TradeUpdate,
    WhatIf,
)

__all__ = [
    'Allocations',
    'AsyncAllocations',
    'AsyncClient',
    'AsyncFeed',
    'AsyncOrders',
    'AsyncTrade',
    'Client',
    'Connecting',
    'Feed',
    'Orders',
    'Trade',
    'connect',
    'connect_async',
]

T = TypeVar('T')


class _ConnectOptions(TypedDict):
    """The camelCase options of ``FixClientCore.connect``."""

    host: str
    port: int
    senderCompId: str
    targetCompId: str
    senderSubId: str | None
    targetSubId: str | None
    onBehalfOf: dict[str, Any] | None
    account: str
    tls: dict[str, Any] | None
    store: str | None
    heartbeat: float
    resetOnLogon: bool
    compression: bool
    timeout: float
    requestTimeout: float | None
    reconnect: float | None
    senderLocationId: str | None
    logonFields: list[tuple[int, str]]
    maxLatency: float | None


def _options(
    host: str,
    port: int,
    sender_comp_id: str,
    account: str,
    target_comp_id: str,
    sender_sub_id: str | None,
    target_sub_id: str | None,
    on_behalf_of: OnBehalfOf | None,
    tls: Tls | None,
    store: str | os.PathLike[str] | None,
    heartbeat: float,
    reset_on_logon: bool,
    compression: bool,
    timeout: float,
    request_timeout: float | None,
    reconnect: float | None,
    sender_location_id: str | None,
    logon_fields: Sequence[tuple[int, str]],
    max_latency: float | None,
) -> _ConnectOptions:
    return {
        'host': host,
        'port': port,
        'senderCompId': sender_comp_id,
        'targetCompId': target_comp_id,
        'senderSubId': sender_sub_id,
        'targetSubId': target_sub_id,
        'onBehalfOf': wire(on_behalf_of),
        'account': account,
        'tls': wire(tls),
        'store': None if store is None else os.fspath(store),
        'heartbeat': heartbeat,
        'resetOnLogon': reset_on_logon,
        'compression': compression,
        'timeout': timeout,
        'requestTimeout': request_timeout,
        'reconnect': reconnect,
        'senderLocationId': sender_location_id,
        'logonFields': [(tag, str(value)) for tag, value in logon_fields],
        'maxLatency': max_latency,
    }


def connect(
    host: str,
    port: int,
    *,
    sender_comp_id: str,
    account: str,
    target_comp_id: str = 'IB',
    sender_sub_id: str | None = None,
    target_sub_id: str | None = None,
    on_behalf_of: OnBehalfOf | None = None,
    tls: Tls | None = None,
    store: str | os.PathLike[str] | None = None,
    heartbeat: float = 30.0,
    reset_on_logon: bool = False,
    compression: bool = False,
    timeout: float = 10.0,
    request_timeout: float | None = 60.0,
    reconnect: float | None = None,
    sender_location_id: str | None = None,
    logon_fields: Sequence[tuple[int, str]] = (),
    max_latency: float | None = 120.0,
) -> Client:
    """Log on to IB's FIX gateway (or your stunnel) at ``host:port``.

    ``sender_comp_id`` is SenderCompID (49), your IB user name unless IB
    agreed another value; ``account`` (1) goes on every order that sets
    none. ``store`` keeps sequence numbers and sent messages in a file, so a
    restarted process continues the session; ``reconnect`` logs on again
    that many seconds after the session drops (trades keep their state).
    ``timeout`` bounds the logon, ``request_timeout`` each request
    (``None`` waits forever). ``logon_fields`` are extra ``(tag, value)``
    pairs on the Logon (for example IB's 553 and 554); ``max_latency`` is the
    largest accepted difference in seconds between IB's SendingTime and the
    local clock (``None`` skips the check). Use the client as a context manager to log
    out at the end.
    """
    options = _options(
        host,
        port,
        sender_comp_id,
        account,
        target_comp_id,
        sender_sub_id,
        target_sub_id,
        on_behalf_of,
        tls,
        store,
        heartbeat,
        reset_on_logon,
        compression,
        timeout,
        request_timeout,
        reconnect,
        sender_location_id,
        logon_fields,
        max_latency,
    )
    return Client(_ibkit.FixClientCore.connect(options, True))


def connect_async(
    host: str,
    port: int,
    *,
    sender_comp_id: str,
    account: str,
    target_comp_id: str = 'IB',
    sender_sub_id: str | None = None,
    target_sub_id: str | None = None,
    on_behalf_of: OnBehalfOf | None = None,
    tls: Tls | None = None,
    store: str | os.PathLike[str] | None = None,
    heartbeat: float = 30.0,
    reset_on_logon: bool = False,
    compression: bool = False,
    timeout: float = 10.0,
    request_timeout: float | None = 60.0,
    reconnect: float | None = None,
    sender_location_id: str | None = None,
    logon_fields: Sequence[tuple[int, str]] = (),
    max_latency: float | None = 120.0,
) -> Connecting:
    """Like ``connect``, for asyncio: ``fix = await connect_async(...)`` or
    ``async with connect_async(...) as fix:`` (logs out at the end)."""
    options = _options(
        host,
        port,
        sender_comp_id,
        account,
        target_comp_id,
        sender_sub_id,
        target_sub_id,
        on_behalf_of,
        tls,
        store,
        heartbeat,
        reset_on_logon,
        compression,
        timeout,
        request_timeout,
        reconnect,
        sender_location_id,
        logon_fields,
        max_latency,
    )
    return Connecting(options)


class Connecting:
    """A FIX logon in progress; await it, or use it with ``async with``."""

    def __init__(self, options: _ConnectOptions) -> None:
        self._options: _ConnectOptions = options
        self._client: AsyncClient | None = None

    async def _connect(self) -> AsyncClient:
        return AsyncClient(await _ibkit.FixClientCore.connect(self._options, False))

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
            self._client.close()


# ---- feeds ---------------------------------------------------------------------


class Feed(Generic[T]):
    """What IB sends from now on, as it arrives. A reader that falls far
    behind skips the oldest items. It ends when the session closes; leaving
    the loop or the ``with`` block, or ``close()``, stops it."""

    def __init__(self, core: _ibkit.FixFeedCore, item: Callable[[Any], T]) -> None:
        self._core: _ibkit.FixFeedCore = core
        self._item: Callable[[Any], T] = item

    def close(self) -> None:
        self._core.close()

    def __iter__(self) -> Iterator[T]:
        try:
            while True:
                value = self._core.next(True)
                if value is None:
                    return
                yield self._item(value)
        finally:
            self._core.close()

    def __enter__(self) -> Self:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self._core.close()


class AsyncFeed(Generic[T]):
    """What IB sends from now on, as it arrives. A reader that falls far
    behind skips the oldest items. It ends when the session closes; leaving
    the loop or the ``async with`` block, or ``close()``, stops it."""

    def __init__(self, core: _ibkit.FixFeedCore, item: Callable[[Any], T]) -> None:
        self._core: _ibkit.FixFeedCore = core
        self._item: Callable[[Any], T] = item

    def close(self) -> None:
        self._core.close()

    async def __aiter__(self) -> AsyncIterator[T]:
        try:
            while True:
                value = await self._core.next(False)
                if value is None:
                    return
                yield self._item(value)
        finally:
            self._core.close()

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self._core.close()


# ---- clients -------------------------------------------------------------------


class Client:
    """A logged-on FIX session with IB; made by ``ibkit.fix.connect``."""

    orders: Orders
    allocations: Allocations

    def __init__(self, core: _ibkit.FixClientCore) -> None:
        self._core: _ibkit.FixClientCore = core
        self.orders = Orders(core)
        self.allocations = Allocations(core)

    @property
    def account(self) -> str:
        """The account (1) of orders that set none."""
        return self._core.account()

    @property
    def is_connected(self) -> bool:
        """True while the session is logged on."""
        return self._core.is_connected()

    def bulletins(self) -> Feed[Bulletin]:
        """IB's bulletins (35=B), when the session is set up for them."""
        return Feed(
            self._core.feed('bulletins'), lambda value: from_wire(Bulletin, value)
        )

    def reports(self) -> Feed[ExecutionReport]:
        """Every ExecutionReport: of this client's orders, of orders placed
        in TWS or by an earlier process, liquidations, and the reports of a
        drop-copy session."""
        return Feed(
            self._core.feed('reports'), lambda value: from_wire(ExecutionReport, value)
        )

    def messages(self) -> Feed[Message]:
        """Every application message IB sends."""
        return Feed(
            self._core.feed('messages'), lambda value: from_wire(Message, value)
        )

    def send(self, msg_type: str, fields: Sequence[tuple[int, object]]) -> None:
        """Send any application message for what this API does not cover;
        the session adds the header. IB rejects message types other than
        D, F, G, H, J, AB and AC."""
        self._core.send(msg_type, [(tag, str(value)) for tag, value in fields])

    def close(self) -> None:
        """Log out. Open feeds end and waiting calls fail."""
        self._core.close()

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
    """A logged-on FIX session with IB; made by ``ibkit.fix.connect_async``."""

    orders: AsyncOrders
    allocations: AsyncAllocations

    def __init__(self, core: _ibkit.FixClientCore) -> None:
        self._core: _ibkit.FixClientCore = core
        self.orders = AsyncOrders(core)
        self.allocations = AsyncAllocations(core)

    @property
    def account(self) -> str:
        """The account (1) of orders that set none."""
        return self._core.account()

    @property
    def is_connected(self) -> bool:
        """True while the session is logged on."""
        return self._core.is_connected()

    def bulletins(self) -> AsyncFeed[Bulletin]:
        """IB's bulletins (35=B), when the session is set up for them."""
        return AsyncFeed(
            self._core.feed('bulletins'), lambda value: from_wire(Bulletin, value)
        )

    def reports(self) -> AsyncFeed[ExecutionReport]:
        """Every ExecutionReport: of this client's orders, of orders placed
        in TWS or by an earlier process, liquidations, and the reports of a
        drop-copy session."""
        return AsyncFeed(
            self._core.feed('reports'), lambda value: from_wire(ExecutionReport, value)
        )

    def messages(self) -> AsyncFeed[Message]:
        """Every application message IB sends."""
        return AsyncFeed(
            self._core.feed('messages'), lambda value: from_wire(Message, value)
        )

    def send(self, msg_type: str, fields: Sequence[tuple[int, object]]) -> None:
        """Send any application message for what this API does not cover;
        the session adds the header. IB rejects message types other than
        D, F, G, H, J, AB and AC."""
        self._core.send(msg_type, [(tag, str(value)) for tag, value in fields])

    def close(self) -> None:
        """Log out. Open feeds end and waiting calls fail."""
        self._core.close()

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self.close()


# ---- orders --------------------------------------------------------------------


class Orders:
    """Orders: ``fix.orders``."""

    def __init__(self, core: _ibkit.FixClientCore) -> None:
        self._core: _ibkit.FixClientCore = core

    def place(self, contract: TwsContract, order: Order) -> Trade:
        """Send a new order (35=D). The returned ``Trade`` follows it until
        it is done."""
        return Trade(self._core.place(wire(contract), wire(order), None))

    def place_with(self, contract: TwsContract, order: Order, extras: Extras) -> Trade:
        """``place`` with the IB tags that have no field in the order."""
        return Trade(self._core.place(wire(contract), wire(order), wire(extras)))

    def place_combo(
        self,
        contract: TwsContract,
        legs: Sequence[Leg],
        order: Order,
        extras: Extras | None = None,
    ) -> Trade:
        """Send a combo order (35=AB): ``contract`` is the combo (symbol,
        ``BAG``, exchange, currency) and each leg has its own side. IB reads
        the price as a debit (positive) or credit (negative)."""
        return Trade(
            self._core.place_combo(
                wire(contract), wire(list(legs)), wire(order), wire(extras or Extras())
            )
        )

    def exercise(
        self,
        contract: TwsContract,
        order: Order,
        kind: ExerciseType,
        revocable: bool = False,
    ) -> Trade:
        """Exercise or lapse an option position (35=D with 6809 and 8012).
        IB enables this per session; IB takes only irrevocable lapses."""
        return Trade(
            self._core.exercise(
                wire(contract), wire(order), ExerciseType(kind).value, revocable
            )
        )

    def preview(self, contract: TwsContract, order: Order) -> WhatIf:
        """The margin and commission of ``order`` without placing it
        (6091=1). Raises ``OrderRejectedError`` when IB rejects it."""
        return from_wire(WhatIf, self._core.preview(wire(contract), wire(order), True))

    def status(self) -> list[Trade]:
        """Every open order of the account (35=H with ClOrdID ``*``), also
        those placed in TWS or by an earlier process; each trade follows
        its order from now on."""
        return [Trade(t) for t in self._core.status(True)]

    def open(self) -> list[Trade]:
        """The orders of this client that are not done, without asking IB."""
        return [Trade(t) for t in self._core.open()]


class AsyncOrders:
    """Orders: ``fix.orders``."""

    def __init__(self, core: _ibkit.FixClientCore) -> None:
        self._core: _ibkit.FixClientCore = core

    def place(self, contract: TwsContract, order: Order) -> AsyncTrade:
        """Send a new order (35=D). The returned ``AsyncTrade`` follows it
        until it is done."""
        return AsyncTrade(self._core.place(wire(contract), wire(order), None))

    def place_with(
        self, contract: TwsContract, order: Order, extras: Extras
    ) -> AsyncTrade:
        """``place`` with the IB tags that have no field in the order."""
        return AsyncTrade(self._core.place(wire(contract), wire(order), wire(extras)))

    def place_combo(
        self,
        contract: TwsContract,
        legs: Sequence[Leg],
        order: Order,
        extras: Extras | None = None,
    ) -> AsyncTrade:
        """Send a combo order (35=AB): ``contract`` is the combo (symbol,
        ``BAG``, exchange, currency) and each leg has its own side. IB reads
        the price as a debit (positive) or credit (negative)."""
        return AsyncTrade(
            self._core.place_combo(
                wire(contract), wire(list(legs)), wire(order), wire(extras or Extras())
            )
        )

    def exercise(
        self,
        contract: TwsContract,
        order: Order,
        kind: ExerciseType,
        revocable: bool = False,
    ) -> AsyncTrade:
        """Exercise or lapse an option position (35=D with 6809 and 8012).
        IB enables this per session; IB takes only irrevocable lapses."""
        return AsyncTrade(
            self._core.exercise(
                wire(contract), wire(order), ExerciseType(kind).value, revocable
            )
        )

    async def preview(self, contract: TwsContract, order: Order) -> WhatIf:
        """The margin and commission of ``order`` without placing it
        (6091=1). Raises ``OrderRejectedError`` when IB rejects it."""
        return from_wire(
            WhatIf, await self._core.preview(wire(contract), wire(order), False)
        )

    async def status(self) -> list[AsyncTrade]:
        """Every open order of the account (35=H with ClOrdID ``*``), also
        those placed in TWS or by an earlier process; each trade follows
        its order from now on."""
        return [AsyncTrade(t) for t in await self._core.status(False)]

    def open(self) -> list[AsyncTrade]:
        """The orders of this client that are not done, without asking IB."""
        return [AsyncTrade(t) for t in self._core.open()]


def _changed(
    order: Order,
    total_quantity: float | None,
    lmt_price: float | None,
    aux_price: float | None,
    tif: str | None,
    good_till_date: str | None,
    order_ref: str | None,
) -> Order:
    """``order`` with the changes of ``Trade.modify``."""
    changes = {
        name: value
        for name, value in (
            ('total_quantity', total_quantity),
            ('lmt_price', lmt_price),
            ('aux_price', aux_price),
            ('tif', tif),
            ('good_till_date', good_till_date),
            ('order_ref', order_ref),
        )
        if value is not None
    }
    if not changes:
        raise InvalidArgumentError(
            'modify() got no changes; pass at least one of total_quantity=, '
            'lmt_price=, aux_price=, tif=, good_till_date= or order_ref=, for '
            'example trade.modify(lmt_price=151)'
        )
    return dataclasses.replace(order, **changes)


class Trade:
    """A placed FIX order. Its state comes from IB's ExecutionReports and is
    read on access, so it is always current."""

    def __init__(self, core: _ibkit.FixTradeCore) -> None:
        self._core: _ibkit.FixTradeCore = core

    def __repr__(self) -> str:
        return f'Trade(cl_ord_id={self.cl_ord_id!r}, status={self.status!s})'

    @property
    def cl_ord_id(self) -> str:
        """The ClOrdID (11) that IB last accepted for this order."""
        return self._core.cl_ord_id()

    @property
    def cl_ord_ids(self) -> list[str]:
        """Every ClOrdID of the order: the order, then each modify and cancel."""
        return self._core.cl_ord_ids()

    @property
    def order_id(self) -> str:
        """IB's OrderID (37); empty until IB acknowledges the order."""
        return self._core.order_id()

    @property
    def contract(self) -> Contract:
        return from_wire(Contract, self._core.contract())

    @property
    def order(self) -> Order:
        """The order as IB last accepted it."""
        return from_wire(Order, self._core.order())

    @property
    def status(self) -> TradeStatus:
        """From OrdStatus (39) of IB's last report."""
        return decode(TradeStatus, self._core.status())

    @property
    def filled(self) -> float:
        return self._core.filled()

    @property
    def remaining(self) -> float:
        return self._core.remaining()

    @property
    def avg_fill_price(self) -> float | None:
        return self._core.avg_fill_price()

    @property
    def fills(self) -> list[Fill]:
        return [from_wire(Fill, f) for f in self._core.fills()]

    @property
    def reports(self) -> list[ExecutionReport]:
        """Every ExecutionReport of this order, first to last."""
        return [from_wire(ExecutionReport, r) for r in self._core.reports()]

    def wait(self, timeout: float | None = None) -> TradeStatus:
        """Wait until the order is done: ``FILLED`` or ``CANCELLED``.
        Raises ``OrderRejectedError`` when IB rejected it and
        ``ibkit.errors.TimeoutError`` after ``timeout`` seconds."""
        return decode(TradeStatus, self._core.wait(timeout, True))

    def updates(self) -> Iterator[TradeUpdate]:
        """Every status change, fill, bust and correction since the order
        was placed, in order, then new ones as they arrive. Ends after the
        order is done or the session closes."""
        return iter(
            Feed(self._core.updates(), lambda value: from_wire(TradeUpdate, value))
        )

    def modify(
        self,
        *,
        total_quantity: float | None = None,
        lmt_price: float | None = None,
        aux_price: float | None = None,
        tif: str | None = None,
        good_till_date: str | None = None,
        order_ref: str | None = None,
    ) -> None:
        """Send the order again with the given changes (35=G, or 35=AC for
        a combo) and wait for IB's answer. IB changes quantity, prices,
        DAY/GTC, expiry and order reference; combos only quantity and
        price. Raises ``CancelRejectedError`` when IB refuses; the order
        then works on unchanged."""
        changed = _changed(
            self.order,
            total_quantity,
            lmt_price,
            aux_price,
            tif,
            good_till_date,
            order_ref,
        )
        self._core.modify(wire(changed), True)

    def pause(self) -> None:
        """Pause the order (a modify with 6521=1); ``resume`` starts it again."""
        self._core.pause(True)

    def resume(self) -> None:
        self._core.resume(True)

    def cancel(self) -> None:
        """Ask IB to cancel the order (35=F) and wait until it is cancelled.
        Raises ``CancelRejectedError`` when IB refuses, for example when the
        order filled first."""
        self._core.cancel(True)

    def refresh(self) -> TradeStatus:
        """Ask IB for the status of this order (35=H) and wait for it."""
        return decode(TradeStatus, self._core.refresh(True))


class AsyncTrade:
    """A placed FIX order. Its state comes from IB's ExecutionReports and is
    read on access, so it is always current."""

    def __init__(self, core: _ibkit.FixTradeCore) -> None:
        self._core: _ibkit.FixTradeCore = core

    def __repr__(self) -> str:
        return f'AsyncTrade(cl_ord_id={self.cl_ord_id!r}, status={self.status!s})'

    @property
    def cl_ord_id(self) -> str:
        """The ClOrdID (11) that IB last accepted for this order."""
        return self._core.cl_ord_id()

    @property
    def cl_ord_ids(self) -> list[str]:
        """Every ClOrdID of the order: the order, then each modify and cancel."""
        return self._core.cl_ord_ids()

    @property
    def order_id(self) -> str:
        """IB's OrderID (37); empty until IB acknowledges the order."""
        return self._core.order_id()

    @property
    def contract(self) -> Contract:
        return from_wire(Contract, self._core.contract())

    @property
    def order(self) -> Order:
        """The order as IB last accepted it."""
        return from_wire(Order, self._core.order())

    @property
    def status(self) -> TradeStatus:
        """From OrdStatus (39) of IB's last report."""
        return decode(TradeStatus, self._core.status())

    @property
    def filled(self) -> float:
        return self._core.filled()

    @property
    def remaining(self) -> float:
        return self._core.remaining()

    @property
    def avg_fill_price(self) -> float | None:
        return self._core.avg_fill_price()

    @property
    def fills(self) -> list[Fill]:
        return [from_wire(Fill, f) for f in self._core.fills()]

    @property
    def reports(self) -> list[ExecutionReport]:
        """Every ExecutionReport of this order, first to last."""
        return [from_wire(ExecutionReport, r) for r in self._core.reports()]

    async def wait(self, timeout: float | None = None) -> TradeStatus:
        """Wait until the order is done: ``FILLED`` or ``CANCELLED``.
        Raises ``OrderRejectedError`` when IB rejected it and
        ``ibkit.errors.TimeoutError`` after ``timeout`` seconds."""
        return decode(TradeStatus, await self._core.wait(timeout, False))

    def updates(self) -> AsyncIterator[TradeUpdate]:
        """Every status change, fill, bust and correction since the order
        was placed, in order, then new ones as they arrive. Ends after the
        order is done or the session closes."""
        return aiter(
            AsyncFeed(self._core.updates(), lambda value: from_wire(TradeUpdate, value))
        )

    async def modify(
        self,
        *,
        total_quantity: float | None = None,
        lmt_price: float | None = None,
        aux_price: float | None = None,
        tif: str | None = None,
        good_till_date: str | None = None,
        order_ref: str | None = None,
    ) -> None:
        """Send the order again with the given changes (35=G, or 35=AC for
        a combo) and wait for IB's answer. IB changes quantity, prices,
        DAY/GTC, expiry and order reference; combos only quantity and
        price. Raises ``CancelRejectedError`` when IB refuses; the order
        then works on unchanged."""
        changed = _changed(
            self.order,
            total_quantity,
            lmt_price,
            aux_price,
            tif,
            good_till_date,
            order_ref,
        )
        await self._core.modify(wire(changed), False)

    async def pause(self) -> None:
        """Pause the order (a modify with 6521=1); ``resume`` starts it again."""
        await self._core.pause(False)

    async def resume(self) -> None:
        await self._core.resume(False)

    async def cancel(self) -> None:
        """Ask IB to cancel the order (35=F) and wait until it is cancelled.
        Raises ``CancelRejectedError`` when IB refuses, for example when the
        order filled first."""
        await self._core.cancel(False)

    async def refresh(self) -> TradeStatus:
        """Ask IB for the status of this order (35=H) and wait for it."""
        return decode(TradeStatus, await self._core.refresh(False))


# ---- allocations ---------------------------------------------------------------


class Allocations:
    """Post-trade allocations (35=J): ``fix.allocations``. Each call waits
    for IB's first ack, usually ``RECEIVED``; IB accepts or rejects after the
    allocation deadline, on ``acks()``. Raises ``AllocationRejectedError``
    when IB rejects at once."""

    def __init__(self, core: _ibkit.FixClientCore) -> None:
        self._core: _ibkit.FixClientCore = core

    def send(self, allocation: Allocation) -> AllocationAck:
        """Send a new allocation."""
        return from_wire(
            AllocationAck, self._core.allocate('send', '', wire(allocation), True)
        )

    def replace(self, alloc_id: str, allocation: Allocation) -> AllocationAck:
        """Replace the allocation ``alloc_id`` (before the deadline)."""
        return from_wire(
            AllocationAck,
            self._core.allocate('replace', alloc_id, wire(allocation), True),
        )

    def cancel(self, alloc_id: str, allocation: Allocation) -> AllocationAck:
        """Cancel the allocation ``alloc_id`` (before the deadline)."""
        return from_wire(
            AllocationAck,
            self._core.allocate('cancel', alloc_id, wire(allocation), True),
        )

    def acks(self) -> Feed[AllocationAck]:
        """Every AllocationAck (35=P) from now on, also the accept or reject
        after the deadline."""
        return Feed(
            self._core.feed('acks'), lambda value: from_wire(AllocationAck, value)
        )


class AsyncAllocations:
    """Post-trade allocations (35=J): ``fix.allocations``. Each call waits
    for IB's first ack, usually ``RECEIVED``; IB accepts or rejects after the
    allocation deadline, on ``acks()``. Raises ``AllocationRejectedError``
    when IB rejects at once."""

    def __init__(self, core: _ibkit.FixClientCore) -> None:
        self._core: _ibkit.FixClientCore = core

    async def send(self, allocation: Allocation) -> AllocationAck:
        """Send a new allocation."""
        return from_wire(
            AllocationAck,
            await self._core.allocate('send', '', wire(allocation), False),
        )

    async def replace(self, alloc_id: str, allocation: Allocation) -> AllocationAck:
        """Replace the allocation ``alloc_id`` (before the deadline)."""
        return from_wire(
            AllocationAck,
            await self._core.allocate('replace', alloc_id, wire(allocation), False),
        )

    async def cancel(self, alloc_id: str, allocation: Allocation) -> AllocationAck:
        """Cancel the allocation ``alloc_id`` (before the deadline)."""
        return from_wire(
            AllocationAck,
            await self._core.allocate('cancel', alloc_id, wire(allocation), False),
        )

    def acks(self) -> AsyncFeed[AllocationAck]:
        """Every AllocationAck (35=P) from now on, also the accept or reject
        after the deadline."""
        return AsyncFeed(
            self._core.feed('acks'), lambda value: from_wire(AllocationAck, value)
        )
