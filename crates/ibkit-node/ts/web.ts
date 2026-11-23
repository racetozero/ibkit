// @ibkit/node/web: IBKR's Web API (Client Portal API). Every operation is a
// method of a namespace of `Client`, with typed requests and answers; the
// Rust core does the HTTP, the authentication and IBKR's rate limits. A
// subpath of its own (like Python's `ibkit.web`), because its `Client`,
// `Orders` and `Contracts` have the names of the TWS ones.
//
// ```ts
// import { connect } from '@ibkit/node/web';
// const web = await connect(); // the local Client Portal Gateway
// await web.session.init({ publish: true, compete: false });
// const { accounts } = await web.accounts.list();
// ```
export {
  ConnectionError,
  DecodeError,
  HttpStatusError,
  IbkitError,
  InvalidArgumentError,
  OAuthError,
  TimeoutError,
  WebOrderRejectedError,
} from "./errors.js"
export * from "./web/api.js"
export * from "./web/client.js"
export type * from "./web/models.js"
export type { Document, Input } from "./web/wire.js"
export { KeepAlive } from "./web/wire.js"
