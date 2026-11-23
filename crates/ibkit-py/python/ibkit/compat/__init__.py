"""Interfaces of other Interactive Brokers libraries on the ibkit engine.

``ibkit.compat.ib_async`` is the ib_async / ib_insync interface (``IB`` with
``req*`` methods, live ``Ticker`` objects and events). Existing code needs
only the import changed: ``from ib_async import ...`` becomes
``from ibkit.compat.ib_async import ...``.
"""
