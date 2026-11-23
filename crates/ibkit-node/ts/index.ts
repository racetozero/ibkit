// @ibkit/node: Interactive Brokers TWS API and ibkit control on the ibkit
// Rust core. IB's FIX interface is at `@ibkit/node/fix`, IBKR's Web API at
// `@ibkit/node/web`.
export * from "./account.js"
export * from "./client.js"
export * from "./errors.js"
export * from "./gateway.js"
export * from "./market.js"
export * from "./models.js"
// The TWS one; `@ibkit/node/gateway` has the gateway's `ConfigUpdate`.
export type { ConfigUpdate } from "./models.js"
// The IB order features of `Order.withAlgo`, `withOca` and `withAdjustableStop`.
export type { AdjustableStop, Algo, AlgoWindow, OcaType, RiskAversion, Trail } from "./fix/order.js"
export { native } from "./native.js"
export * from "./services.js"

import { native } from "./native.js"
/** Version of the native addon. */
export const version = (): string => native.version()
