// @ibkit/node/fix: IB's FIX interface in the shape of the TWS API. It is a
// subpath of its own (like Python's `ibkit.fix`) because its `connect`,
// `Client`, `Orders`, `Trade` and `Order` have the names of the TWS ones.
//
// ```ts
// import { connect, Contract, Order } from '@ibkit/node/fix';
// await using fix = await connect({ port: 4101, senderCompId: 'myuser', account: 'U1234567', store: 'ibkit-fix.seq' });
// const trade = fix.orders.place(Contract.stock('AAPL'), Order.midpointPeg('buy', 100, 150));
// await trade.done();
// ```
export {
  AllocationRejectedError,
  CancelRejectedError,
  ConnectionError,
  FixOrderRejectedError as OrderRejectedError,
  IbkitError,
  InvalidArgumentError,
  LogonError,
  NotConnectedError,
  TimeoutError,
} from "./errors.js"
export * from "./fix/client.js"
export * from "./fix/models.js"
export * from "./fix/order.js"
