# ibkit

[![CI](https://github.com/racetozero/ibkit/actions/workflows/ci.yml/badge.svg)](https://github.com/racetozero/ibkit/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/racetozero/ibkit?sort=semver)](https://github.com/racetozero/ibkit/releases)
[![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust)](https://github.com/racetozero/ibkit/blob/main/rust-toolchain.toml)
[![Downloads](https://img.shields.io/github/downloads/racetozero/ibkit/total)](https://github.com/racetozero/ibkit/releases)
[![crates.io](https://img.shields.io/crates/v/ibkit?label=crates.io)](https://crates.io/crates/ibkit)
[![npm](https://img.shields.io/npm/v/%40ibkit%2Fnode?label=npm)](https://www.npmjs.com/package/@ibkit/node)
[![PyPI](https://img.shields.io/pypi/v/ibkit-sdk?label=PyPI)](https://pypi.org/project/ibkit-sdk/)
[![Python](https://img.shields.io/pypi/pyversions/ibkit-sdk)](https://pypi.org/project/ibkit-sdk/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](#license)

**Trade with Interactive Brokers from Python, TypeScript or Rust, and keep IB
Gateway logged in without touching it.**

ibkit is a fast Interactive Brokers client with a Rust core. It speaks all three
IBKR APIs (the TWS socket API, the Web API and FIX) with one modern API in
Python, TypeScript and Rust. It also includes the
[ib_async](https://github.com/ib-api-reloaded/ib_async) API, so existing
programs move over by changing one import.

It also ships `ibkit`, a command that starts IB Gateway, logs in (including the
second factor), answers its dialogs, and brings it back after restarts,
disconnects and crashes. It replaces IBC and IBAutomater, and runs on your
desktop, on a server, in Docker or in Kubernetes.

```sh
ibkit gateway tui
```

That command opens a terminal workspace where you enter your login, press `r`,
and approve the login on your phone. Gateway is then ready for your code on port 4002.

<img width="1822" height="1185" alt="image" src="https://github.com/user-attachments/assets/23306746-071b-4f9c-8208-26cf051cd30f" />
<img width="1822" height="1185" alt="image" src="https://github.com/user-attachments/assets/9b94acb3-b3e6-4a01-866b-a2d342c12b60" />
<img width="746" height="596" alt="image" src="https://github.com/user-attachments/assets/4e0e9e21-259d-4a2b-bb70-ffe6815597ab" />

## Install

### The `ibkit` command

On macOS or Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/racetozero/ibkit/main/install.sh | sh
```

On Windows (x64, experimental):

```powershell
powershell -ExecutionPolicy ByPass -c "irm https://raw.githubusercontent.com/racetozero/ibkit/main/install.ps1 | iex"
```

Or use Homebrew: `brew install racetozero/tap/ibkit`.

The installer picks the release for your machine, checks its SHA-256 checksum,
and puts `ibkit` in `~/.local/bin` with its Gateway agent beside it. Update
later with `ibkit update` (or `brew upgrade racetozero/tap/ibkit` for Homebrew).
You also need [IB Gateway](https://www.interactivebrokers.com/en/trading/ibgateway-latest.php)
from IBKR; `ibkit` finds the version that IBKR's installer put in its default
place.

### The SDKs

```sh
uv add ibkit-sdk        # Python 3.11+, `import ibkit` (or pip install ibkit-sdk)
bun add @ibkit/node     # Node.js 22+ and Bun (or npm install @ibkit/node)
cargo add ibkit         # Rust
```

The Python and Node packages include the compiled Rust core. There is nothing
else to build.

## Why ibkit

- **A modern API.** Typed results, errors that say what to fix, streams that
  clean up after themselves, and the same shape in Python, TypeScript and Rust.
  Python has a sync and an asyncio client with the same methods.
- **Your ib_async code keeps working.** `ibkit.compat.ib_async` has ib_async's
  classes, method names, arguments and events, sync and asyncio.
- **Fast.** The Rust core decodes 21.9 million tick messages per second, about
  ten times ib_async's decoder ([numbers](#performance)).
- **Always current.** A `Trade` reads its status and fills from the core when
  you access them, so there is never a stale copy.
- **All of IBKR, checked by CI.** Every request and callback of IB's
  official TWS API client (1052.01, server versions up to 226, text and
  protobuf), every operation and WebSocket topic of IBKR's Web API reference
  (2.41.0, with OAuth 1.0a and 2.0) and every message and IB tag of IBKR's
  FIX manual (2025-001) is mapped to where you reach it in Python, TypeScript
  and Rust. [`api-map/`](api-map) lists each one; the few that ibkit sends
  for you or does not offer say why. `scripts/check_api_map.py` fails CI when
  a mapped method is missing in any language.
- **One API in three languages.** Python, TypeScript and Rust share one core, the
  same objects and the same error kinds.
- **Gateway that stays up.** `ibkit gateway` logs in, enters TOTP codes or waits
  for IB Key, handles IBKR's daily restart, and recovers from faults without a
  limit. It stops and tells you when only a person can fix the problem.
- **Built for servers.** A Docker image, a Helm chart, health checks,
  Prometheus metrics, webhook alerts and a REST and WebSocket control API.

## Use the SDK

Start TWS or IB Gateway with the API turned on (or let
[`ibkit gateway`](#automate-ib-gateway) do it), then connect. The examples use
TWS's paper port 7497; IB Gateway's paper port is 4002.

The API has the same shape in every language. A connection has a part for
each thing you do: `contracts` finds the one contract you mean and its option
chains, `market` gives quotes, depth, tick-by-tick data and bars, `history`
gives historical bars, ticks and schedules, `orders` places, previews and
lists orders, and `account` gives positions, values and P&L. `scanner`,
`news`, `advisor`, `wsh` and `display_groups` cover the rest of TWS. Calls
that TWS can keep updating also have a stream form (account values,
positions, summaries, P&L, news ticks). Each placed order is a `Trade` that
you can wait on, follow, modify (any order field) and cancel, with its fills,
commission reports and TWS's order state.
Errors that TWS reports for a call fail that call, with the TWS code; absent
values are `None` or `null`, never NaN; times are UTC date-times.

### Python

```python
import ibkit
from ibkit import Order, Side

with ibkit.connect(port=7497, client_id=1) as ib:
    aapl = ib.contracts.stock('AAPL')          # ContractNotFoundError, AmbiguousContractError
    quote = ib.market.quote(aapl)
    print(quote.bid, quote.ask, quote.mid)

    with ib.market.stream(aapl) as quotes:    # cancelled when the block ends
        for quote in quotes:
            print(quote.last)
            break

    trade = ib.orders.place(aapl, Order.limit(Side.BUY, 100, 150.0))
    trade.modify(limit_price=149.5)
    print(trade.wait(timeout=30))             # TradeStatus.FILLED; OrderRejectedError
```

The asyncio client has the same methods as coroutines:

```python
async with ibkit.connect_async(port=7497, client_id=1) as ib:
    aapl = await ib.contracts.stock('AAPL')
    async with ib.market.stream(aapl) as quotes:
        async for quote in quotes:
            print(quote.mid)
```

The sync client does not need an event loop, so it also works in notebooks and
scripts. Blocking waits release the GIL and stop on Ctrl-C.
[Python guide](crates/ibkit-py/README.md).

**Coming from ib_async?** The ib_async API is in `ibkit.compat.ib_async`, with
ib_async's classes, method names, arguments and events. Change
`from ib_async import ...` to `from ibkit.compat.ib_async import ...`. The
differences are small:

- Fields of `Trade` and `Ticker` are always current; there is no stale copy.
- Sizes are floats (as in ib_async). `Order.usePriceMgmtAlgo` defaults to `None`
  (IB's default) instead of `False`.
- `ib.run()`, `util.startLoop()`, `IBC`/`Watchdog` and the tick bar operators
  (`TimeBars`, `TickBars`, ...) are not included. `ibkit gateway` takes the
  place of `IBC` and `Watchdog`.

### TypeScript

```ts
import { connect, Contract, Order } from "@ibkit/node"

await using ib = await connect({ port: 7497, clientId: 1 })
const aapl = await ib.contracts.stock("AAPL")
console.log((await ib.market.quote(aapl)).bid)

await using quotes = ib.market.stream(aapl) // cancelled when disposed
for await (const quote of quotes) {
  console.log(quote.last)
  break
}

const trade = ib.orders.place(aapl, Order.limit("buy", 100, 150))
console.log(await trade.done({ signal: AbortSignal.timeout(30_000) }))
```

The Web API is `@ibkit/node/web` and FIX is `@ibkit/node/fix`, in the same
shape. [TypeScript guide](crates/ibkit-node/README.md).

### Rust

```rust
use ibkit::{Client, Order, Side};

#[tokio::main]
async fn main() -> ibkit::Result<()> {
    let ib = Client::connect("127.0.0.1:7497").client_id(1).await?;
    let aapl = ib.contracts().stock("AAPL").await?;

    let mut quotes = ib.market().stream(&aapl)?; // cancelled when dropped
    if let Some(quote) = quotes.next().await {
        println!("mid {:?}", quote?.mid());
    }

    let trade = ib.orders().place(&aapl, Order::limit(Side::Buy, 100.0, 150.0))?;
    println!("{:?}", trade.done().await?);
    Ok(())
}
```

The ib_async-style engine is `ibkit::compat::ib_async::IB`.

### Web API and FIX

The Web API client has a typed method for every operation of IBKR's Web API
reference, grouped as `session`, `accounts`, `portfolio`, `contracts`,
`market`, `orders`, `alerts`, `watchlists`, `scanner`, the FA and account
management groups and more. It signs in through the local Client Portal
Gateway, OAuth 1.0a or OAuth 2.0, and waits as needed to stay within IBKR's
rate limits, so your IP address is not blocked. `stream()` is the WebSocket and
`flex.statement` fetches Flex statements. The models and methods are generated
from IBKR's OpenAPI documents (`scripts/gen_web_api.py`).

```python
from ibkit import web

client = web.connect()                 # the Client Portal Gateway at localhost:5000
accounts = client.accounts.list().accounts or ()
positions = client.portfolio.positions(accounts[0], 0)
```

The FIX client is a FIX 4.2 session (TCP or TLS, with resend and recovery)
whose orders are `Trade`s, as with TWS, with IB's order types, algos and tags
as typed builders, plus combos, previews, allocations, exercises and
bulletins.

```python
from ibkit import fix

with fix.connect('127.0.0.1', 4101, sender_comp_id='myuser', account='U1234567') as session:
    order = fix.Order.midpoint_peg('buy', 100, 150.0).algo(fix.Algo.vwap(max_pct_vol=0.1))
    trade = session.orders.place(fix.Contract.stock('AAPL'), order)
    print(trade.wait(timeout=30))      # TradeStatus.FILLED, or fix.OrderRejectedError
```

In Rust they are `ibkit_web::Client` and `ibkit_fix::Client`.

### Crates

| Crate        | What it does                                                                 |
| ------------ | ---------------------------------------------------------------------------- |
| `ibkit`      | The TWS client (every TWS request), plus the ib_async-style engine           |
| `ibkit-tws`  | The TWS wire protocol, every request and server message, and an async client |
| `ibkit-web`  | The Web API client (every operation), WebSocket, OAuth 1.0a and 2.0, Flex    |
| `ibkit-fix`  | The FIX client, FIX 4.2 codec and session layer, TCP/TLS, IB order mapping   |
| `ibkit-py`   | The `ibkit` Python package (PyO3)                                            |
| `ibkit-node` | The `@ibkit/node` package for Node.js and Bun (napi-rs)                      |

## Automate IB Gateway

IB Gateway logs out every day, asks for a second factor, and opens dialogs that
wait for a click. `ibkit gateway` does those tasks for you. A small native agent
inside Gateway's Java process fills in the login, enters TOTP codes, answers the
dialogs, sets the API options and reports Gateway's state. The `ibkit` command
around it restarts Gateway when something goes wrong and keeps the API port
ready for your code.

### Use a separate username for automation

IBKR allows only one brokerage session per username across TWS, IB Gateway,
Client Portal, IBKR Mobile and the Web API. If your automation logs in with your
primary username, opening the mobile app or the web portal ends the automated
session, and the automated login can log you out. Make a second username just
for API workflows:

1. Log in to the IBKR Client Portal, open the user menu (top right) and choose
   **Settings**.
2. Under **Account Settings**, open **Users & Access Rights** and click **+** next
   to **Users**.
3. Answer **Yes** to "Is this a secondary user for the primary account holder?",
   pick a username and password, and allow **TWS** trading access.
4. Sign any pending forms under the notification bell, then wait for IBKR to
   approve the user (usually about a day).
5. Log in once with the new username to finish setup, and give it two-factor
   authentication (see `IB_TOTP_SECRET` below).

Market data subscriptions belong to each username, so subscribe on the new one
if your code needs live data. Use this username for `IB_USERNAME` and keep your
primary login for manual trading. See IBKR's
[Managing Multiple Sessions](https://www.interactivebrokers.com/docs/web-api/authentication/multiple-sessions).

### On your desktop

```sh
ibkit gateway tui
```

1. In **Settings**, enter your username and password under **Login**, and pick
   paper or live trading. Add your Mobile Authenticator secret to have TOTP
   codes entered for you.
2. Press `r` to start Gateway, then approve the IB Key request on your phone
   (unless you added the secret).
3. The **Overview** shows the session state, the API address and a live event
   log. Press `?` to see every key.

Your login is used only for that run unless you turn on **Save credentials**.

### On a server

```sh
export IB_USERNAME=... IB_PASSWORD=...
export IB_TOTP_SECRET=...        # optional: the Mobile Authenticator secret
ibkit gateway run
```

`run` stays in the foreground and prints JSON events. The default is paper
trading on port 4002; add `--trading-mode live --api-port 4001` for a live
account. Without `IB_TOTP_SECRET`, the login waits for IB Key approval on your
phone. Every setting is a flag, an `IBKIT_*` variable or a key in a
`config.toml` ([example](crates/ibkit-gateway/config.example.toml));
`ibkit gateway config` shows what is in effect.

From another terminal:

```sh
ibkit gateway status                 # state, session and recovery
ibkit gateway health --kind ready    # logged in and the API answers
ibkit gateway reconnect-account      # reconnect without a new login
ibkit gateway restart                # new login
ibkit gateway stop
```

When a fault needs a person (a wrong password or an account task in IBKR's
portal), the controller stops Gateway and waits in the `halted` state instead of
retrying until IBKR locks the account. Correct the fault, then run
`ibkit gateway restart`.

### From your code

Set `control_listen = "127.0.0.1:5800"` and a token in `IBKIT_CONTROL_TOKEN` to
serve the control API. The SDKs have clients for it:

```python
from ibkit.gateway import Control, GatewayClient

gw = GatewayClient()                      # http://127.0.0.1:5800, token from IBKIT_CONTROL_TOKEN
print(gw.status()['state'])
gw.control(Control.RECONNECT_ACCOUNT)
for event in gw.events():
    print(event['event'])
```

```ts
import { Control, GatewayClient } from "@ibkit/node/gateway"

const gw = new GatewayClient("http://127.0.0.1:5800")
console.log((await gw.status()).state)
await gw.control(Control.ReconnectAccount)
```

### In Docker

The [Dockerfile](Dockerfile) builds an image with IB Gateway, a private Xvfb
display and the controller, for amd64 and arm64. It runs as a non-root user and
keeps Gateway's settings and restart tokens on a volume:

```sh
docker build --target runtime -t ibkit-gateway .
docker run -d --name ibkit --restart unless-stopped \
  --env-file /secure/ibkit.env \
  -v ibkit-state:/var/lib/ibkit \
  -p 127.0.0.1:4002:4004 --stop-timeout 45 ibkit-gateway
```

`/secure/ibkit.env` holds `IB_USERNAME`, `IB_PASSWORD` and, if you use it,
`IB_TOTP_SECRET`. Any other setting can come from the environment too, such as
`IBKIT_TRADING_MODE=live`. `--restart unless-stopped` is safe: after a fault
that needs a person, a restarted container waits instead of logging in again.
Keep `--stop-timeout` above 30 s, so that Gateway can log out of IBKR before
Docker kills it.

Keep the container private:

- **Publish ports on loopback** (`-p 127.0.0.1:...`) or on a private network,
  never on a public address. The API port accepts orders with no
  authentication or encryption of its own, and Gateway sees every client of
  the container as 127.0.0.1, so its trusted-IP setting does not protect it.
  Use `api_allowed_sources` to limit which addresses can connect.
- **Keep credentials out of the image and the command line.** Use an env file
  that only you can read, or mount files and set `IBKIT_USERNAME_FILE` and
  `IBKIT_PASSWORD_FILE`.
- **The control API has no TLS.** Turn it on only with a random token of 16 or
  more characters, publish it on loopback, and put a TLS proxy in front of it
  for remote access.
- **VNC is off by default.** If you turn it on for an account task, use a
  password file, publish it on loopback, and connect through an SSH tunnel.

### In Kubernetes

The [Helm chart](charts/ibkit-gateway) runs one replica with a persistent
volume, non-root permissions, separate liveness and readiness probes, and an
optional Prometheus ServiceMonitor. The liveness probe passes while the
controller waits for a person, so Kubernetes does not restart that pod into
another login. Credentials come from a Secret that you create; the chart never
creates or embeds them:

```sh
kubectl create secret generic ibkit-credentials \
  --from-file=username=/secure/username --from-file=password=/secure/password
helm upgrade --install trading charts/ibkit-gateway
```

The chart's NetworkPolicy is on by default and denies all inbound traffic. Allow
only the pods that trade through Gateway, on the ports they use:

```yaml
# values.yaml
networkPolicy:
  enabled: true
  ingress:
    - from:
        - podSelector:
            matchLabels:
              app.kubernetes.io/name: my-trading-bot
      ports:
        - port: api
    - from: # only if controlApi.serviceMonitor is on
        - namespaceSelector:
            matchLabels:
              kubernetes.io/metadata.name: monitoring
          podSelector:
            matchLabels:
              app.kubernetes.io/name: prometheus
      ports:
        - port: control
```

A rule without `ports` opens every port of the pod, including the control API
and VNC, so always name the ports.

> [!IMPORTANT]
> On a cluster that trades a live account, lock Gateway down to only the pods
> that need it. Anything that reaches the API port can place orders in your
> account, and anything that reaches the control API with its token can change
> the login. Use zero-trust, deny-by-default network policies: Kubernetes
> NetworkPolicy, or your CNI's own policies (for example Cilium's
> `CiliumNetworkPolicy` or Calico's `GlobalNetworkPolicy`) for a cluster-wide
> default deny. Allow only trusted pods by label, and deny everything else.
> NetworkPolicy has no effect unless the cluster's CNI enforces it (Cilium,
> Calico and Antrea do; plain Flannel does not), so check that a pod outside
> the allow list cannot connect before you trade.

Also keep the Service as `ClusterIP` (never `LoadBalancer` or `NodePort`), limit
who can read the credentials and control token Secrets with RBAC, and open the
VNC port only with `kubectl port-forward` when you need it.

Read the [Gateway guide](crates/ibkit-gateway/README.md) for every setting, the
TUI keys, the control API, metrics, alerts and the limits.

## Performance

`cargo run --release -p ibkit-bench` on the development machine (Apple Silicon,
macOS); numbers vary by machine:

| Path                            | Throughput               |
| ------------------------------- | ------------------------ |
| decode TICK_PRICE               | 21.9 M msg/s (46 ns/msg) |
| decode EXECUTION_DATA           | 2.5 M msg/s              |
| encode PLACE_ORDER              | 4.8 M msg/s              |
| FIX parse ExecutionReport       | 7.7 M msg/s              |
| socket → decode → Ticker update | 10.9 M msg/s             |
| `ibkit gateway run` memory      | 7 MB                     |

For comparison, ib_async's decoder alone handles 2.05 M TICK_PRICE msg/s on the
same machine (Python 3.15, no ticker update).

`ibkit gateway run` uses 7 MB of memory when benchmarked.

## Development

```
just test        # cargo nextest run --workspace, then doctests
just test-stress # repeat the networked tests 30 times (finds races)
just py-test     # build the extension with maturin, run pytest
just node-test   # build the Node addon, type-check, bun test
just test-all    # Rust, Python and TypeScript
just fmt         # format and lint everything (prek: rustfmt, clippy, ruff, oxfmt)
just bench       # throughput numbers
just gen-python-types   # regenerate python/ibkit/compat/ib_async/_types.py and ibkit-node/ts/types.ts from the Rust types
just jvm         # JVM agent tests (needs JAVA_HOME and a display)
just tui-check   # drive the `ibkit gateway tui` against a fixture
just chart-check # helm lint plus config validation of the rendered chart
just image       # build the Gateway container image
```

The tests run against in-process fakes of TWS, FIX and Gateway; nothing
connects to IB.

## In memory of Ewald de Wit

ibkit stands on the shoulders of [ib_insync](https://github.com/erdewit/ib_insync),
which Ewald de Wit wrote and maintained for years. ib_insync showed that the TWS
API could be easy to use, with a linear style of programming, an `IB` object that
stays in sync with TWS or Gateway, and a fully asynchronous core for those who
needed it. Many people learned to trade programmatically with his library, and
its ideas live on in [ib_async](https://github.com/ib-api-reloaded/ib_async) and
in this project.

Ewald passed away on 11 March 2024, after a serious illness. Thank you, Ewald.

## License

ibkit is licensed under the MIT License. See [LICENSE](LICENSE).

ibkit is not affiliated with or endorsed by Interactive Brokers. IB, IBKR and IB
Gateway are names of Interactive Brokers LLC. IB Gateway is IBKR's proprietary
software; get it from IBKR and use it under their terms.
