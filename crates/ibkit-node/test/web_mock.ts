// A local HTTP server that records the requests of the Web API client, and
// clients pointed at it: the support of crates/ibkit-web/tests in TypeScript.
import { generateKeyPairSync } from "node:crypto"
import { Client } from "../ts/web/client.js"
import { native } from "../ts/native.js"

/** One request as the server received it. */
export interface Seen {
  method: string
  path: string
  query: [string, string][]
  headers: Headers
  body: string
  /** The body as JSON: a JWT body (`application/jwt`, `text/plain`) as its
   * claims without `iss`, `iat` and `exp`, a form as an object of strings,
   * and an empty body as `null`. */
  json(): unknown
}

export const jwtClaims = (jwt: string): Record<string, unknown> =>
  JSON.parse(Buffer.from(jwt.split(".")[1] ?? "", "base64url").toString())

/** A server that answers the n-th request with `replies[n]` (the last one
 * repeats); a reply is a body, or `[contentType, body]`. */
export async function mockServer(...replies: (string | [string, string])[]) {
  const seen: Seen[] = []
  const waiting: (() => void)[] = []
  let n = 0
  const server = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    async fetch(request) {
      const url = new URL(request.url)
      const body = await request.text()
      const headers = request.headers
      seen.push({
        method: request.method,
        path: url.pathname,
        query: [...url.searchParams.entries()],
        headers,
        body,
        json() {
          const type = headers.get("content-type") ?? ""
          if (body === "") return null
          if (type.startsWith("application/jwt") || type.startsWith("text/plain")) {
            const { iss, iat, exp, ...claims } = jwtClaims(body)
            return claims
          }
          if (type.startsWith("application/x-www-form-urlencoded"))
            return Object.fromEntries(new URLSearchParams(body))
          return JSON.parse(body)
        },
      })
      for (const wake of waiting.splice(0)) wake()
      const reply = replies[Math.min(n++, replies.length - 1)] ?? "{}"
      const [type, text] = typeof reply === "string" ? ["application/json", reply] : reply
      return new Response(text, { headers: { "content-type": type } })
    },
  })
  const root = `http://127.0.0.1:${server.port}`
  let read = 0
  return {
    root,
    seen,
    /** The next request that is not an OAuth 2.0 token request. */
    async next(): Promise<Seen> {
      const deadline = Date.now() + 5000
      for (;;) {
        while (read < seen.length) {
          const s = seen[read++]!
          if (s.path !== "/oauth2/api/v1/token") return s
        }
        if (Date.now() > deadline) throw new Error("the client sent no request within 5 s")
        await new Promise<void>((wake) => {
          waiting.push(wake)
          setTimeout(wake, 100)
        })
      }
    },
    [Symbol.asyncDispose]: async () => {
      server.stop(true)
    },
  }
}

/** A PEM key made once per test run; RSA key generation is slow. */
export const PRIVATE_KEY = generateKeyPairSync("rsa", {
  modulusLength: 1024,
  privateKeyEncoding: { type: "pkcs1", format: "pem" },
  publicKeyEncoding: { type: "spki", format: "pem" },
}).privateKey

/** A client of `options` without its OAuth session start, which `connect`
 * runs: the table test checks each request on its own. */
export const client = (options: Record<string, unknown>) =>
  new Client(
    new native.WebClientCore({
      acceptInvalidCerts: false,
      timeout: 30,
      oauth: null,
      oauth2: null,
      pacing: false,
      flexUrl: null,
      ...options,
    }),
  )

/** A gateway client without rate limits for the server at `root`. */
export const sessionClient = (root: string) => client({ baseUrl: `${root}/v1/api` })

export const oauth2Config = (root: string) => ({
  clientId: "client",
  keyId: "kid",
  credential: "user1",
  privateKey: PRIVATE_KEY,
  ip: "1.2.3.4",
  authUrl: root,
})

/** An OAuth 2.0 client whose token, `/gw/api` and compliance requests go to `root`. */
export const oauth2Client = (root: string) =>
  client({ baseUrl: `${root}/v1/api`, oauth2: oauth2Config(root) })
