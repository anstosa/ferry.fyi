# Email ticket import

## Availability and scope

The inbound address is `tickets@ferry.fyi`. Shipping code does **not** activate
that address: receiving, processing, sending and public setup each have separate,
default-off gates. Do not change domain MX records or attach the Worker to a live
address as part of local testing. Preserve existing Cloudflare Email Routing.

PDF ingestion renders each eligible original PDF page in the confined decoder
and reads CODE128 and QR codes from the bitmap with zxing-cpp, the same
symbologies the wallet's image scanner accepts. The server does **not** extract
PDF text or run OCR, and it stores neither the PDF nor any page image.

- A manual upload is synchronous: the signed-in request decodes the PDF, adds
  each code to the account wallet and returns the codes found and how many were
  new. The wallet shows them immediately and reports the count.
- Mail receipts are decoded in the background. Their numeric barcodes wait as
  pending receipt codes and are imported into the wallet when the mailbox is
  claimed by its verified account. Protected receipt imports admit only numeric
  ticket codes: a QR code holding a ticket number imports as that number, shown
  as a barcode in the wallet. QR links are not imported and mark the receipt
  partial.

Unprotected documents and owner-password-only protected documents whose
permissions allow printing are qualified; the bounded raster is treated as a low
quality print. PDFs needing a user password or denying printing remain
fail-closed. No passwords, protection removal, XMP cleanup, or legacy
text-extraction fallback is part of the renderer. See
[`ticket-email-runtime/README.md`](../ticket-email-runtime/README.md). Use only
synthetic fixtures; never commit private receipts, customer
addresses, payment fragments or real ticket codes.

Account deletion and existing mailbox-erasure actions also remove pending
codes. Pending codes keep their mailbox/generation provenance. Forwarded codes
import only after the **outer sender's** mailbox has a verified account;
a forwarded receipt's inner customer does not own them. Original direct-mail
customer attribution and original-message delivery remain independent of
decoding outcomes.

## Customer setup after activation

Only publish these steps once an authorized real receipt proves that Wave2Go
retains a separate customer/billing email when its delivery email is changed.
Public documentation does not establish the exact controls or menu labels.

1. Sign in to Ferry FYI and verify the email address that appears in the
   receipt's customer/billing block.
2. If Wave2Go offers a separate ticket-delivery address, use `tickets@ferry.fyi`
   there and keep the customer's own billing email unchanged. If there is only
   one address, keep it unchanged and use forwarding instead.
3. Direct, authenticated Wave2Go receipts are processed and the original email
   is sent to the receipt's uniquely identified customer/billing email. Ticket
   barcodes in eligible PDFs are added to the matching verified account.
4. A customer without an eligible verified account receives a generic
   signup/verification prompt with the original receipt. Decoded codes are
   retained and claimed automatically after signup and verification; no second
   forwarding step or opt-in is required.

Alternatively, forward the Wave2Go receipt and its original PDF attachments from
an email matching the customer's verified Ferry FYI account. Forwarded tickets
belong to the **outer forwarding sender**, not the customer named in the inner
receipt. Email authentication proves domain alignment, not independent control
of each local-part inside a sender's domain. When several verified Ferry FYI
accounts share the exact address, for example a Google login and a password
login, every one of them receives the tickets; the accounts are never linked.
Unverified matches receive no wallet tickets. Mailbox erasure still requires a single
verified account for the address.

### Import status replies

When production outbound sending is enabled, an accepted forwarded receipt gets
one plain-text status reply if decoding is unsupported or partial. A completed
account lookup that finds no verified matching account also queues a reply for
successfully decoded tickets still pending for that forwarding address. The
message explains signup or email verification and that retained tickets can be
claimed automatically without forwarding again. A timeout, a malformed provider
record, or an account lookup that exceeds the supported profile limit leaves
the receipt pending for a later check.

Replies use the authenticated outer sender frozen at intake, never an inner
receipt address or `Reply-To`. They contain fixed guidance, with no original
attachment, ticket codes, customer information or account-existence details.
They share the existing durable delivery queue, send/status gates, uncertain-send
reconciliation, generation fence and mailbox erasure. Repeated processing or
account sweeps cannot enqueue another reply for the same receipt. Queuing a
forwarded notice releases that receipt's raw MIME in the same transaction;
pending numeric codes remain claimable. Separate forwards record which pending
sources hold their codes so two receipts can receive individual status replies
without duplicating a wallet ticket. A routine sweep recovers older, unexpired
partial and unreadable forwards. An older complete receipt is eligible while
it still owns a pending code because earlier runtimes did not record which
other receipt held a duplicate. A predecessor sender requires retained
raw MIME and therefore cannot send an original attachment for these notice rows.
Admission allows up to 500 outstanding forward intents, including rawless
notices. New forwards retry when that queue is full. The sender alternates
between due original deliveries and notices when both have work.
Pause new outbound sends before rolling back to a pre-notice server while notices
are unresolved, since that older sender cannot process them and would keep
reserving them. A verification
reply describes the earlier lookup; it does not claim the wallet is still
waiting if verification completed before the reply was delivered.

Messages rejected before durable acceptance receive a permanent SMTP rejection
with forwarding/upload guidance; oversize messages explain the 20 MiB limit.
The Worker logs only the fixed rejection category and HTTP status, not mail
content or addresses. Operational admission and provider failures remain
retryable. Development continues to retain and claim tickets without sending
outbound mail. Provider acceptance does not prove inbox delivery.

After erasing retained mail, automatic import remains suppressed for that
mailbox. The wallet does not expose a re-enable section or automatically undo
erasure. The existing authenticated backend re-enable action is unchanged;
known erased receipts remain suppressed even after a new mailbox generation.

## Processing boundaries

- Cloudflare's exact-address Email Worker relays the genuine SMTP event to
  `POST /api/integrations/ticket-email`, using a dedicated service credential,
  unchanged raw bytes and separate envelope metadata. No browser upload or
  arbitrary destination is accepted.
- The native Rust owner authenticates the request head before large-body
  collection. Its separate bounded collector leaves the ordinary 128 KiB
  limit untouched. Durable database acceptance precedes SMTP acknowledgment;
  temporary capacity/provider failures remain retryable.
- The bounded MIME classifier validates the first ordered receiving-MX
  `Authentication-Results` field (`mx.cloudflare.net`) and aligned DMARC result,
  single outer author and coherent receipt/customer data. It freezes routing
  and original-message identity before any PDF parsing.
- PDF extraction runs in a separate credential-free private task. Its output
  contains ticket candidates only and cannot choose the account, forwarding
  address or mail template. PDFs needing a user password or denying printing are
  rejected before rendering. No password or restriction removal is implemented.
- Membership is stored in `UserSettings.appMetadata.tickets`; `UserTickets`
  remains the upstream lookup cache. Typed add/remove commands and database
  protection preserve imports against stale whole-list settings updates.
- Account attribution requires a current verified Auth0 match, and imports go
  to every verified account with the exact address (at most eight). A fair,
  rate-limited reconciliation sweep recovers later signup/verification without
  requiring an app visit. Scheduler cadence is not an unconditional claim SLA.
- Original-receipt delivery is independent of import/lookup success. The native
  sender uses the fixed Forward Email API origin with credentials scoped to
  `tickets@ferry.fyi`. It preserves the captured message as one `.eml` attachment
  without impersonating Wave2Go. Provider acceptance does not prove delivery to
  the customer inbox. The runtime polls provider status; it does not blindly
  retry an uncertain send or treat a missing lookup as proof no send occurred.

## Development PDF upload and email custody

Guests and search see the public Tickets page with a sign-in link; the wallet
mounts only after sign-in resolves. `/ticket-email-erase` is the only private,
`noindex` ticket document; both documents deny framing.
`TICKET_PDF_UPLOAD_ENABLED=1` enables the PDF picker and authenticated
`POST /api/tickets/import-pdf-v1` independently of mail admission. The endpoint
accepts raw `application/pdf`, at most 20 MiB and 12 pages, and returns 200 with
`{ body: { tickets, added, pageCount, partial } }` only after the wallet
transaction commits. `tickets` lists the saved wallet references found, in page
order (QR codes use the same `qr:` + `encodeURIComponent` form as the browser
scanner); `added` counts those that were new to the wallet; `partial` means
more than 50 codes were found or a QR link was too long to save. Each code is
an explicit wallet add, so re-uploading restores a ticket the holder removed,
and a PDF with no codes returns an empty list without touching the wallet. It
never returns the original PDF or page images. The retired
`POST /api/tickets/parse-pdf` returns 410; it never falls back to extraction.

The native decoder transport uses fixed private `POST /decode-v1`, with
separate upload/email worker containers and capacity; configured `/render-v1`
and `/parse` URLs normalize to it. Each document is limited to 12 pages of at
most 2,200 pixels per edge/4 million pixels and 50 distinct codes. Rust
validates the complete framed reply, UTF-8 text and code limits before any
wallet or pending write. Email receipts allow 24 pages and 50 codes in total;
each accepted receipt reserves its 50 pending-code slots until it settles.
Existing durable holds still gate mail processing.

Manual uploads use the authenticated subject, never a supplied email/owner ID,
and recheck session validity under the deletion fence before writing to the
wallet. Mail retains its classifier-frozen owner and generation; temporary
failures retain raw custody/holds for retry, and a receipt without any
importable code is marked unsupported rather than falsely successful. Retried
publication is idempotent per mailbox, generation and code. Terminal/rawless
historical mail is not backfilled, and page rows stored by the earlier image
pipeline are no longer read.

`TICKET_EMAIL_RENDER_PAUSED=1` pauses decoding only, leaving existing claim,
erasure, prior delivery and raw retention available under the physical owner.
`TICKET_EMAIL_PROCESS_ENABLED=0` still stops claims; it is not a selective render
pause. Long rendering and short maintenance have distinct reserved scheduler
slots. Verify paused custody separately from the ingress-401 admission probe.
New admission stays fail-closed while an accepted old raw receipt lacks its
image-capacity hold. Do not enable a mixed old-native/new-client deployment.

Legacy email-erasure links are bridged before application/auth/diagnostic
startup to the dedicated `/ticket-email-erase` confirmation page. Capabilities
stay in short-lived memory, are scrubbed from URLs, and are redeemed only after
an explicit action; neither login nor opening the link redeems them.

Production remains default-off. ARM64/Fargate decoder qualification is still a
release gate. The schema baseline for the 61-migration set is
`tests/fixtures/backend-effects/observed-schema.json`, captured with
`scripts/capture-schema-baseline.cjs` on a fresh PostgreSQL 16; the same capture
reproduces the historical 57-migration receipt exactly. Recapture it the same way
for any later migration rather than editing the pinned values.

The supervised dev deployment uses restartable Docker containers:

- `ferry-ticket-dev-native`: signed dev account/mail owner, loopback HTTPS,
  marked development DB, physical scheduler custody and retention.
- `ferry-ticket-dev-pdf` and `ferry-ticket-dev-upload-pdf`: identical non-root,
  read-only, confined renderers, on separate loopback-only ports.
- `ferry-ticket-dev-client`: Vite, with only account, mail and PDF routes
  proxied to native; other API routes keep using the existing Express server.

`scripts/start-ticket-email-dev.py --binary /path/to/verified/ferry-dev-server`
provisions a fresh deployment after both local images have been built. It never
replaces an existing native custody container implicitly. It stores private
environment, stable replay references, binary and local TLS state outside Git
under `~/.config/ferry-fyi/ticket-email-dev/`. The frontend mounts only the
public TLS certificate, not native secrets or its private key. The local TLS
certificate lasts 90 days; renew it with a coordinated native/frontend rollout
before expiry. All four containers restart independently of the invoking shell.
Do not restart the original Compose app or remove the custody containers while
retained mail exists: native remains the account/erasure and retention owner.

Dev receiving requires the actual native scheduler to be Active with admission
open; generic HTTP readiness alone does not enable receipt acceptance. Dev can
claim tickets for verified accounts but **cannot send outbound email or mutate
Auth0 identities**. Account deletion, owner-admin user operations and iOS identity mutation return an explicit
unavailable error in this mode. Signed-in verified customers can instead erase
retained dev mail and pending tickets with the explicit page control backed by
`POST /api/user/tickets/email/erase`; already-saved wallet tickets and their
Auth0 account remain unchanged. Future imports pause until explicitly reopened.

Local/tunnel qualification passed: the actual public PDF API returned two
synthetic codes; a duplicate synthetic MIME submission returned 202 twice,
stored one receipt and produced two pending tickets. These are synthetic
transport tests, not live SMTP or real receipt compatibility evidence. The
synthetic dev mailbox was erased through the canonical database erasure function
afterward, and browser test storage was cleared. Verification also passed 131
linked native tests, 111 targeted client/server tests, 11 parser/confinement
tests, five supervisor tests, four Worker tests, full TypeScript checks and
JavaScript lint, browser/SSR/server artifact builds, and desktop/mobile rendered
upload checks. The management adapter retains a 4 KiB client-credential bound
and a distinct 16 KiB printable bearer bound; this prevents valid large Auth0
management tokens from blocking signup claims. A synthetic missing-account
lookup now completes without the former claim error and leaves tickets pending
until erasure.

**Current inbox blocker:** Cloudflare Worker upload returned 403 because the
existing operator token lacks Account → Workers Scripts → Edit. No Worker or
`tickets@ferry.fyi` rule was created by that failed request. Public email setup
remains hidden. After the permission is repaired, upload the dedicated Worker,
disable HTTP/previews and attach only the exact tickets rule to dev. Then run
`scripts/start-ticket-email-dev.py --publish-setup`; it verifies the enabled
exact rule and the Worker's dev ingress binding before advertising the mailbox.
Cloudflare's restored inbound MX and other forwarding rules remain unchanged.

## Deployment configuration

### 1. Forward Email: outbound only

1. Add or select `ferry.fyi` in your existing paid Forward Email account. Set
   it up for outbound sending only; do not follow inbound MX replacement steps.
   In **My Account → Domains → Settings → Outbound SMTP Configuration**, use
   the domain-specific DKIM and Return-Path records Forward Email provides and
   verify DMARC. Review any SPF or DMARC changes against the existing records
   before publishing; do not create competing records, remove existing SES
   DKIM records, or change Auth0 mail. Wait for [outbound SMTP approval](https://forwardemail.net/en/faq#do-i-need-approval-to-enable-smtp).
2. Create or select the exact `tickets@ferry.fyi` alias and generate a password
   for that alias. The runtime uses the [raw-message outbound API](https://forwardemail.net/en/email-api#create-outbound-smtp-email)
   at `api.forwardemail.net`, not IMAP or a Forward Email inbound webhook.
   Confirm the paid plan covers this fixed transactional receipt flow; if the
   service-use scope is unclear, check with Forward Email before launch.
3. Store the generated alias password as `TICKET_EMAIL_FORWARD_EMAIL_PASSWORD`
   in the native web task's secret store. No account-wide API token, catch-all
   password, or bounce webhook secret is needed. Qualify both sending and
   status lookup with that same alias credential and an authorized test recipient.
   Do not broaden credential scope to work around an unqualified status lookup.

### 2. Cloudflare: inbound only

Use the [email-only Worker](../infra/cloudflare/ticket-email.wrangler.toml)
`ferry-fyi-ticket-email`, with no HTTP route or public preview. Configure
`TICKET_EMAIL_INGRESS_URL` as a text variable: HTTPS on the qualified native
Ferry FYI origin with exact path `/api/integrations/ticket-email`. The regular
[local development tunnel](https://dev.ferry.fyi/tickets) currently serves the
Node compatibility runtime, which refuses this mail endpoint. Do not route live
mail there.

Generate a dedicated `TICKET_EMAIL_INGRESS_SECRET` and put the **same value** in
Cloudflare Worker secrets and the native web task's secret store. The ingress
secret is 32–512 printable non-space ASCII characters; 32 random bytes encoded
as hex is suitable. Then, only after native receiving and retention are ready,
attach the exact [Email Routing rule](https://developers.cloudflare.com/email-service/configuration/email-routing-addresses/)
`tickets@ferry.fyi` → **Send to a Worker** → `ferry-fyi-ticket-email`. Keep the
existing MX, catch-all, and other aliases unchanged. Do not put any Forward Email
credential in Cloudflare. If using dashboard setup, no Cloudflare API token is
needed at runtime; Worker upload and route binding require operator access to
the account and zone.

### 3. Native task and browser configuration

Keep secrets in their respective stores, never in chat, source, shell arguments,
Terraform values, browser settings, or logs. Add the secret values to the
existing Secrets Manager app-config JSON (`app_config_secret_arn`) without
replacing any other keys. Terraform's dedicated ticket email controls inject
only the required JSON-key references into the native web task; do not add
`TICKET_EMAIL_*` keys to the generic `app_secret_keys` list. Existing Auth0
Management API credentials still need the user-read scope for verified account
lookup; no new Auth0 mail credentials are needed.

| Secret | Value and placement |
| --- | --- |
| `TICKET_EMAIL_INGRESS_SECRET` | Dedicated generated secret, identical in Worker and native task |
| `TICKET_EMAIL_REPLAY_SECRET` | Separate stable secret in the same 32–512 printable non-space ASCII format, native task only. Preserve it across restarts and rollback. |
| `TICKET_EMAIL_FORWARD_EMAIL_PASSWORD` | Forward Email generated password for `tickets@ferry.fyi`, native task only |

The nonsecret Terraform variable `ticket_email_parser_image` (qualified private
ARM64 ECR image pinned by digest) provisions the parser; it defaults to `null`. Publish the image with the manual **Publish ticket PDF decoder**
workflow, which runs the decoder and seccomp tests on native ARM64, pushes an
immutable tag to the dedicated `-ticket-pdf` ECR repository and prints the digest
reference. Use the `ticket_email_runtime_wiring` Terraform output for the two
parser settings, without enabling anything implicitly.

Set `ticket_pdf_upload_enabled = true` to run a second decoder service for
signed-in uploads. It reuses the same image and isolation but never shares mail
capacity, and it injects only `TICKET_PDF_UPLOAD_ENABLED` and
`TICKET_PDF_UPLOAD_URL`. The upload button also needs the repository variable
`TICKET_PDF_UPLOAD_ENABLED=1` (default `0`) on the next release build. No ticket-specific SES,
SNS, SQS, or AWS mail IAM settings are needed; existing Auth0 SES stays in place.

The native task must already have native readiness and the acknowledged Rust
scheduler. The five Terraform controls below default to `false`. Set custody
to `true` only after qualification; it provides `TICKET_EMAIL_QUALIFIED=1`,
`TICKET_EMAIL_SCHEDULER_ACK=1`, and the stable replay secret reference. The
other switches independently inject only their own capability flags and
credentials.

Example for full activation **after** provisioning the qualified parser,
populating the secrets, and verifying the provider gates in this runbook:

```hcl
ticket_email_custody_enabled           = true
ticket_email_receive_enabled           = true
ticket_email_process_enabled           = true
ticket_email_forward_email_configured  = true
ticket_email_send_enabled              = true
```

- Receiving adds `TICKET_EMAIL_RECEIVE_ENABLED=1`, the classifier path, and
  the ingress secret reference. The separate Cloudflare routing rule is still
  required.
- Processing adds `TICKET_EMAIL_PROCESS_ENABLED=1` and the classifier and
  private PDF endpoint settings. It requires the qualified parser image.
- Provider configuration injects the alias password reference for delivery
  reconciliation. Only sending adds `TICKET_EMAIL_SEND_ENABLED=1` for new
  customer receipts.
- The mailbox sweep defaults to 6 checks per minute; the runtime supports
  `TICKET_EMAIL_CLAIMS_PER_MINUTE` from 1 to 30.

Pause admission, parsing, and new sends while preserving retention, erasure and
read-only provider reconciliation:

```hcl
ticket_email_custody_enabled           = true
ticket_email_receive_enabled           = false
ticket_email_process_enabled           = false
ticket_email_forward_email_configured  = true
ticket_email_send_enabled              = false
```

If removing the outbound credential, also set
`ticket_email_forward_email_configured = false` and retain custody with its
stable replay secret; provider polling stops but retention and erasure continue.
The ordinary production image deploy inherits the live task definition; it does
not read Terraform variables or populate new secret references. Review the
native task-definition and migration rollout separately before activation.
Keep the browser/SSR build flag `TICKET_EMAIL_SETUP_ENABLED` off until the
staged setup is verified. It is separate from the ECS runtime controls.

Unknown sends can be resolved only through the canonical owner-admin boundary:
`POST /api/admin/ticket-email/resolve` accepts an opaque `attempt`, an opaque
`evidence` reference and `outcome` (`delivered`, `failed` or `resend`). The fixed
confirmation is `RESOLVE TICKET EMAIL`, or `RESEND MAY DUPLICATE RECEIPT` for a
new resend attempt. Never put receipt contents or customer details in evidence.
The operation is audited and cannot specify a recipient, message body or sender.
It is not a public resend endpoint and is unavailable without the configured
native mail capability.

The Node compatibility runtime has no mail route. Its wallet API supports the
same command contract, but it is not an alternate email processor. A Vite/Node tunnel test does not qualify production Rust behavior.

The parser task has no application task role, secrets, shared web filesystem or
PID namespace. Permit only the web security group on its fixed private port.
To avoid paid interface endpoints, decoder tasks run in the public subnets with
a public IP and outbound HTTPS only, which they use to pull the image and send
logs. The decoder's server process is therefore not network-isolated; the
renderer child that touches PDF content is network-denied by its seccomp
launcher. Security groups alone do not block AmazonProvidedDNS. Qualify the network-denied child launcher, closed
inherited file descriptors, non-dumpable parent, resource limits and credential
absence on the actual ARM64/Fargate platform; a local process is not that proof.

## Rollout, privacy and operations

1. Apply migrations only through a separately qualified additive compatibility
   rollout. The ordinary deployment intentionally stops on migration differences.
2. Deploy guarded writers and command-capable clients before accepting imports.
   Legacy full-list changes on protected wallets receive `409
   ticket_wallet_changed`; test a visible refresh/update recovery path.
3. Qualify real Cloudflare authentication/header order and SMTP timing, parser
   isolation, separate Wave2Go customer field, Forward Email alias approval,
   `.eml` attachment fidelity, alias-scoped status polling, and unknown-send
   behavior. Keep all live admission/sending/setup gates off if any
   prerequisite fails. Do not perform purchases or provider mutations without
   explicit authority.
4. Enable receiving, processing, delivery and public setup independently only
   during an explicitly authorized activation. Publish customer setup only
   after a controlled synthetic send to an authorized recipient and a supported
   real receipt confirm the routing and delivery behavior. Rollback pauses mail
   admission, processing, or sending as needed without removing the custody
   scheduler and replay secret while accepted mail remains. Never restore stale
   wallet writers or discard accepted work.

Keep raw private mail separate from compact pending codes. The reviewed design
limits raw retention to seven days after terminal settlement and thirty days
from acceptance. Before a hard purge, every unfinished raw-dependent extraction
and delivery must receive an explicit independent failure disposition, not a
false success or retryable job without bytes. Successfully extracted pending
codes remain claimable until claimed or erased. Never evict accepted messages to
make capacity; apply admission quotas before SMTP acknowledgment.

Deletion must use the existing subject lock and mailbox-generation fence. A
send authorized before deletion may already be in flight and cannot be recalled;
its late completion must not recreate erased content. Preserve only sensitive,
minimal semantic suppression markers needed to recognize known erased receipts
on redelivery. Do not call those markers anonymous or infer original send time
from untrusted message headers. Account application deletion and encrypted
backup expiry are separate promises. Restore and key rotation must preserve
suppression or keep that namespace disabled.

Alert on admission/processing backlog, parser failures/limits, raw storage,
claim latency, provider throttling, delivery failures and unknown send age.
Use opaque job/attempt IDs and fixed reason codes, never customer addresses,
receipt text, message headers or ticket identifiers in telemetry.

## Verification

Run Worker tests with `node --test infra/cloudflare/ticket-email-worker.test.mjs`.
Use the parser runtime's documented tests and synthetic fixture generator.
Run the native unit, PostgreSQL and actual HTTP smoke harnesses separately from
client/server TypeScript tests. Rebuild browser and SSR artifacts together,
rebuild the native binary and restart the local release before checking
[the local ticket wallet](https://dev.ferry.fyi/tickets). Record whether that
release actually runs Rust; don't present Node UI evidence as native proof.

## Local implementation verification — 2026-12-21

The implemented, default-off path passed:

- 109 targeted client/server/shared Vitest cases, full TypeScript checks and
  client/server/shared JavaScript lint.
- 120 linked native runtime unit cases; focused wallet contract and Rust tests.
- Real disposable PostgreSQL wallet contention, tombstone and cleanup tests,
  plus the actual TypeScript adapter racing deletion under the authorization lock.
- Native HTTPS admission with an unauthorized head rejected before upload, a
  477,809-byte synthetic MIME receipt accepted and deduplicated, two distinct
  codes extracted through the isolated PDF container, and unverified-to-verified
  synthetic Auth0 signup recovery plus pre-claim erasure.
- Native mail reservation/retention, forwarded-before-direct delivery intent,
  capability consumption, and erased-receipt replay versus new-generation mail.
- Eleven synthetic Python/parser confinement tests, Worker tests, mocked
  Terraform tests, and a non-root read-only local PDF container smoke.
- Browser/SSR/server artifact builds and desktop/mobile rendering at
  `https://dev.ferry.fyi/tickets`. The tunnel runs the existing Node/Vite stack;
  that browser evidence is separate from the linked native fixture, not a live
  native-mail or outbound provider proof. Cold Vite tunnel hydration can be slow.

Three additive migrations were applied to the local development database only.
No production email, routing, IAM, DNS, deployment, secrets or Git changes were
performed. No protected document was used for the resumed parser tests.

Live Cloudflare SMTP/header behavior, extraction-permitted Wave2Go setup,
Forward Email delivery/status fidelity, ARM64/Fargate isolation and deployment/migration
compatibility remain qualification gates. The historical full optimized schema
inventory comparison was not rebaselined or presented as passing: new migrations
require a separately qualified compatibility receipt before production rollout.

## Prepared local credential entry files

On the implementation host, private files outside Git were prepared at
`~/.config/ferry-fyi/ticket-email-runtime.env` and
`~/.config/ferry-fyi/ticket-email-admin.env` (directory 0700, files 0600).
The runtime file contains independently generated ingress/replay values; its
Forward Email alias password is intentionally blank until provided securely.
The admin file has blank Cloudflare deployment credential/account/zone fields.
Do not paste values into chat or source control. Do not inject the admin file
into the application. Existing AWS deployment access was verified read-only;
no additional AWS access key is requested.

The production workflow now reads the non-secret repository variable
`TICKET_EMAIL_SETUP_ENABLED` (default `0`), validates `0` or `1`, and passes it
into the browser/SSR Docker build. Setting the five ECS activation switches
alone does not publish public setup instructions; set this build variable to
`1` only after qualified routing and receipt behavior, then release matching
browser and SSR artifacts. No repository variable or live gate was changed by
the local implementation.

### Forward Email replacement verification

The replacement passes 123 linked native unit cases, including verified
loopback HTTPS submission/status and exact original receipt bytes, plus the
native disposable PostgreSQL smoke with the production poll-reservation SQL.
The latter checks bounded polling, no downgrade from recipient SMTP acceptance,
retention of unresolved provider acceptance, explicit day-30 failure, and late
status completion after erasure. Credential failures retain pending mail with
provider-wide retry cooldown; ambiguous sends are never automatically resent.
Successful final deliveries are not polled indefinitely.

The activation workflow guard and relevant deployment/API tests pass, browser
and SSR/server artifacts build together, and all 21 mocked Terraform tests pass.
These are local/fixture results, not a live Forward Email send or Cloudflare
activation. No production gate, secret-store value, DNS, routing rule or
repository variable was changed. Existing AWS deployment identity was checked
read-only; required third-party credentials are still missing.

## Local PDF-image rollout — 2026-12-24 UTC

The dev release at `https://dev.ferry.fyi` now uses the image-storage upload and
mail path rather than PDF text/barcode extraction. Browser, SSR and Node server
artifacts were rebuilt together using clean patched dependencies. The final
Rust binary passed 135 linked unit tests and the combined disposable PostgreSQL,
native HTTPS and actual confined-renderer smoke, including verified claims
while a render is held and physical-owner-loss cancellation without publication.

Only the single additive PDF-image migration was applied to the marked loopback
development database, after the original native owner drained gracefully. The
same custody container was restarted with the verified binary; original secrets,
mail flags, replay namespace and TLS identity were retained. Both confined PDF
containers were updated on the same private ports. New/retired upload routes
return 401/410 to unauthenticated empty requests; mail ingress rejects an
unauthenticated empty request with 401, without accepting a message.

The dev Node containers were rebuilt following the incident described in
`docs/dev-node-security-incident.md`; originals remain stopped for evidence.
The user explicitly declined credential rotation and directed restoration. No
production, provider routing, DNS or credentials were changed. This is not a
host-wide or credential-security clearance. The migration inventory production
compatibility gate was not rebaselined. Protected/encrypted PDF rendering,
ARM64/Fargate and live outbound provider mutation qualification remain outside
this verification.

## Customer bundle publication parity — 2026-12-26

Production web, mobile OTA, Android and iOS builds read the same non-secret
repository variables `TICKET_EMAIL_SETUP_ENABLED` and `TICKET_PDF_UPLOAD_ENABLED`
(default `0`). Each publication workflow runs
`scripts/validate-ticket-publication.sh` before building and rejects values other
than `0` or `1`. These build-time values do not activate backend custody,
receiving, processing or delivery, and changing them requires a new bundle.

The mobile OTA workflow previously omitted both variables, so its independently
built bundle could report email import inactive even while the web build and
native backend were enabled. The regression tests in
`tests/server/ticket-email-deploy.test.ts` cover all four publication workflows.
Native store publishing remains separate and requires confirmed platform/version;
fixing OTA does not require a new App Store or Play Store release.
