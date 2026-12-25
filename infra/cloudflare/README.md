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

## Wave2Go ticket email Worker

The [email-only Worker](ticket-email-worker.mjs) streams a bounded original
MIME message from the genuine Cloudflare email event to the native Ferry FYI
inbox. It uses the exact `tickets@ferry.fyi` recipient and does not serve an
HTTP route. Run `node --test infra/cloudflare/ticket-email-worker.test.mjs`
before using the [isolated Worker definition](ticket-email.wrangler.toml).

Use the Worker name `ferry-fyi-ticket-email` and leave HTTP routes, `workers.dev`
and preview URLs disabled. In the Worker settings configure:

- Text variable `TICKET_EMAIL_INGRESS_URL`: HTTPS on the qualified native Ferry
  FYI origin, with the exact path `/api/integrations/ticket-email`. The Worker
  accepts only `ferry.fyi` or `dev.ferry.fyi`; the ordinary Node/Vite dev tunnel
  refuses email and is not a substitute for a qualified native endpoint.
- Secret binding `TICKET_EMAIL_INGRESS_SECRET`: same dedicated generated secret
  as the native runtime. Enter it through [Workers Variables and Secrets](https://developers.cloudflare.com/workers/configuration/secrets/),
  not as a text variable, CLI argument, or checked-in config.

After the native receiver and custody scheduler are qualified and ready, set
exactly one [Email Routing rule](https://developers.cloudflare.com/email-service/configuration/email-routing-addresses/)
with local part `tickets`, domain `ferry.fyi`, action **Send to a Worker**, and
this Worker as the destination. Keep the existing MX, other routes and catch-all
behavior unchanged. Confirm first ordered Cloudflare authentication results,
acknowledgment after durable acceptance, and temporary SMTP retries. Cloudflare
only receives here; Forward Email delivers original receipts separately and its
credentials do not belong in the Worker.

See the [parser runtime runbook](../../ticket-email-runtime/README.md) for the
supported input, local test commands and remaining launch gates.
