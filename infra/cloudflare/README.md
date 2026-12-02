# Production maintenance admission

The [maintenance worker](maintenance-worker.mjs) returns an uncached 503 at
Cloudflare's edge without contacting the origin. Use it to stop public
admission during the [serial Rust cutover](../../docs/rust-backend-cutover.md).
The ECS tunnel sidecar stops with the web task, so it cannot serve a maintenance
response while the service is at zero.

## Verify before production

1. Run `node --test infra/cloudflare/maintenance-worker.test.mjs`.
2. With an authorized Cloudflare owner session, upload the Worker without any
   routes, bindings, secrets, or public preview. Verify an isolated,
   [Access-protected preview](https://developers.cloudflare.com/workers/previews/#access-control)
   with an unauthenticated rejection and the same authenticated HTTP assertions
   as the local tests. Do not test by attaching it to production.
3. Inventory existing Workers routes for the proxied production hostname.
   More-specific routes can take precedence over the catch-all; confirm none
   could continue forwarding app requests. Capture the existing route state.
   Establish a separate private operator probe path to the candidate before the
   window; do not add a public bypass to the maintenance Worker.

## During an approved window only

1. Attach the approved Worker to the exact `ferry.fyi/*` route via
   [Cloudflare Workers Routes](https://developers.cloudflare.com/workers/configuration/routing/routes/).
   Capture the route ID and verify the public homepage, `/readyz`, and an API
   endpoint all return the Worker 503 and are not cached. Do not stop Node
   until the incident commander accepts that check.
2. With the route in place, use private probes to establish candidate readiness
   and connector health. A public Worker 503 proves maintenance, not readiness.
3. At the approved reopen boundary remove only the route ID added in step 1.
   Verify the previous routes are unchanged and public semantic smoke passes.
   Use the same admission control if rollback is needed.
