# Owner admin operations

This guide describes the current owner-only operational controls. The admin UI
is a convenience layer, not an authorization boundary. Treat `/api/admin/*` as
an internal application API rather than a third-party integration.

## Access and confirmation

Every admin route requires a valid Auth0 bearer token and a server-side Auth0
lookup confirming that its subject belongs to Ferry FYI's single configured
owner. Authentication, ownership lookup, or ownership mismatch failures deny
access. Client-side menu or route visibility does not grant access. Admin
responses use `Cache-Control: no-store`.

Mutations require an action-specific confirmation dialog, but the owner does
not type a confirmation phrase. The admin UI displays the trusted target and
runs the mutation only after the owner selects its confirm button. The client
then supplies the normalized phrase `CONFIRM <action> <target>` automatically.
The server derives the canonical target from the trusted route resource and
accepts only the matching action, target, and phrase. It removes the phrase
before calling the domain handler and does not store or log it.

Use the admin UI to review the exact target before confirming. A confirmation
intended for one user, operation, or content item cannot be reused for another
target.

## Camera diagnostics

The admin header's **Detector** action hands off the owner's tab-scoped token
before opening the development detector. Above a camera image, **Detect** starts
an isolated OpenAI iteration for only that camera, using production preparation,
prompt/schema validation, unchanged-image reuse, and lane aggregation. It uses
the latest canonical live source and saved reviewed polygons; it does not
classify unsaved drafts or an older displayed benchmark raster.

`POST /api/admin/camera-detection/ai/runs` accepts exactly a saved `cameraId` for
this scoped action. The AI tab's empty-body start retains the full diagnostic
workflow. Invalid, disabled, unreviewed, and unannotated selections fail before
provider work. Both paths retain owner authorization, no-store responses, the
single-active-run boundary, and the same private history capacity limits.
Starting a run is explicit and can incur provider cost; polling and session
recovery do not replay it. These diagnostics never publish scheduled pipeline
state or enable automatic production inference. **Reset history** keeps its
separate typed confirmation and cancels/fences outstanding diagnostic work.

An explicitly started development shadow trial replaces manual starts and reset
with read-only access to its separate, bounded trial history. Open
`/dev/camera-detection/ai?review=trial` to label retained frames before revealing
model results. Completed blind labels are saved to the owner-only server before
the model comparison appears and reload across browsers. Unsaved answers stay
in the current tab for retry; a failed save never reveals predictions. Existing
browser-only labels can be explicitly migrated per frame. **Review next frame**
randomly samples untagged, reviewable frames across all retained history pages,
not just the next camera or older batch. Exact source/prepared pair aliases are
counted once; tagged pairs are never reopened by this action. Export remains an
optional backup, separate from the immutable inference evidence. See the
[OpenAI camera pipeline](openai-camera-pipeline.md#24-hour-development-shadow-trial)
for the trial limits and reporting workflow.

## Terminal locations and mobile navigation

Open `/admin?tab=terminals` to view and edit two points per terminal. Choose the
terminal, then choose **Toll booth / navigation** or **Dock / public map**. The
selected point appears as a fixed crosshair in the middle of the map. Move the
satellite imagery under it to reposition that point; clicking the map or crosshair
does not place a point. Switching targets or recentering after manual coordinate
edits causes no additional draft changes and preserves the zoom. The editor always
uses satellite imagery with road and place labels, independent of the app's light
or dark theme. A gray dock crosshair and fallback text identify an unsaved WSF
location. Loading or zooming without moving the center never creates a draft
point. Manual latitude and longitude fields remain usable if the map cannot load.
Both values must be present for each configured point and within the supported
ferry region (latitude 45–50, longitude -125–-119).

Saving confirms the `save-terminal-locations` action for `terminal:<id>` and
atomically replaces both points. Clear a point and save to unset it. Locations
are stored in `TerminalLocationSettings`, separately from the periodically
refreshed WSF terminal cache. Booth coordinates are the server-side navigation
destination for all travel methods; an unset booth disables estimates for that
terminal. Saved docks position public terminal markers, including nested route
mates and SSR directory data. Unset docks, or unavailable optional dock storage,
use the upstream WSF location. Booths and owner edit timestamps are not included
in public terminal responses. Saving locations does not enable paid providers.

The internal owner endpoints are `GET /api/admin/terminal-locations` and
`PUT /api/admin/terminal-locations/:terminalId`; both retain the existing owner
authorization and no-store policy. The PUT accepts exactly `booth` and `dock`
point/null fields after confirmation metadata is verified and removed.

On screens narrower than 640px, admin tabs become a custom scrollable dropdown,
not a native select. It preserves `?tab=` deep links, keyboard navigation,
Escape dismissal and focus return. Wider screens retain the tab strip.

## Feature delivery and manual check-ins

The `leaderboards` flag is persisted in the database. Its evaluation order is:

1. An active kill switch denies the feature for everyone.
2. Otherwise, a globally enabled flag permits it for everyone.
3. Otherwise, an explicit authenticated Auth0 subject allowlist may permit it
   for supported subject-aware features.
4. Otherwise, the feature is unavailable.

Public pages and public API decisions use global state only; a subject allowlist
never makes a feature public. There is no percentage rollout or expiry.

Automatic check-ins have an independent `automaticLeaderboardCheckins` child
flag. The owner admin UI manages its global state, exact Auth0 subject allowlist,
and confirmation-gated kill switch separately from `leaderboards`. Evaluation is
kill switch, global enable, then subject allowlist, and the parent leaderboard
decision must also pass. The legacy compact feature update mutates only the
parent and cannot enable or disable the child. Production native capability
flags remain off independently of server rollout state. Manual check-in remains
an open-app foreground interaction.

## User data and sign-out

### Delete Ferry FYI user data

Deleting a user removes Ferry FYI-owned identifying state in one database
transaction, including user settings, feature allowlist entries, leaderboard
profile data, and terminal-presence state. Retained leaderboard check-in/score
records are reassigned to a newly generated, non-linkable anonymous subject so
aggregate scores remain usable. This is irreversible.

The deletion does **not** delete, disable, or otherwise modify the person's
Auth0 identity. A later Auth0 sign-in can therefore create fresh Ferry FYI
state.

### Self-service email verification

The signed-in Account page shows a green check beside Account ID when its email
is verified, or Unverified beneath it with resend and status refresh controls.
Unverified email adds an accessible warning
to the menu button and Account option. Unknown or unavailable verification does
not imply an unverified account, and sending a link never marks an email verified.

`GET /api/user/email-verification` reads the authenticated subject's current
profile. Explicit `POST /api/user/email-verification` requests an Auth0
verification email for that same subject only, with an empty JSON object and
bounded resend limits. Caller-supplied emails or subjects are rejected. Already
verified profiles do not send. Existing session revocation and fixed management
provider boundaries apply; neither endpoint accepts an arbitrary destination.
Production uses the configured Auth0 verification template/provider. Development
can read status but cannot send through the shared Auth0 tenant. This operation
does not use the ticket-mail sender or its credentials.

### Self-service account deletion

The signed-in Account screen exposes a separate permanent account-deletion
flow. It requires the user to type `DELETE`, then `DELETE /api/user` removes
the same Ferry FYI-owned identifying state described above and permanently
deletes the user's Auth0 tenant identity. The app-owned deletion and Auth0
request run inside one database transaction so an Auth0 rejection rolls back
the local changes and leaves the account active for a retry. The committed
revocation watermark prevents an already-issued Ferry FYI access token from
recreating account state after deletion.

The Ferry FYI server M2M application must have Auth0 Management API
`delete:users` scope in addition to the scopes required by other account and
admin operations. Without that scope, self-service deletion fails closed and
the UI asks the user to sign in again and retry if the account remains active.

### Force sign-out

Force sign-out immediately writes a bounded application-token revocation
watermark. Authenticated API routes reject tokens issued at or before that
watermark. The record contains an HMAC of the Auth0 subject rather than the
subject itself and expires after the maximum accepted application token
lifetime (24 hours by default; `APPLICATION_TOKEN_MAX_AGE_SECONDS` can change
that lifetime).

The operation also attempts Auth0 Management API revocation for device
credentials and tenant-supported sessions. Its result names each capability as
`complete` or `unavailable`, with an overall `complete` or `partial` status.
A partial result means Ferry FYI application tokens were revoked but one or
more Auth0 operations could not be completed. It never claims to end an Auth0
SSO session.

## Data operations

The Data operations screen lists every current maintenance operation. It shows
what the operation changes, its usual trigger, and its most recently recorded
run. Scheduled-only rows are informational and cannot be started from the
data-health API.

| Operation                                            | Effect                                                                    | Normal trigger                                                                   |
| ---------------------------------------------------- | ------------------------------------------------------------------------- | -------------------------------------------------------------------------------- |
| `camera-line-detection-refresh`                      | Refreshes camera line-detection results used by camera views.             | Every minute at `:30`; also deferred after web server startup.                   |
| `openai-camera-line-detection-refresh`               | Refreshes isolated owner-only OpenAI camera evidence when explicitly configured. | Five-minute clock boundaries; disabled by default.                         |
| `clear-wsf-memory-cache`                             | Clears the in-memory schedule cache while preserving core route data.     | Daily at 04:00 server time.                                                      |
| `demand-events-refresh`                              | Refreshes school-break and major-sports forecast inputs.                  | Daily at 04:20; also deferred after web server startup.                          |
| `fare-catalog-refresh`                               | Warms current ferry-day and due fare catalogs.                            | Hourly at `:15`, daily at 00:05 America/Los_Angeles, and deferred after startup. |
| `leaderboard-rebuild`                                | Rebuilds leaderboard aggregates from retained check-ins.                  | Manual only.                                                                     |
| `schedule-refresh`                                   | Refreshes WSF sailing schedules and schedule cache data.                  | Daily at 04:05 server time.                                                      |
| `supporter-entitlement-reconcile`                    | Retries pending RevenueCat webhooks and Supporter entitlement work.       | Every minute at `:20`; also available manually.                                  |
| `supporter-provider-action-window-cleanup`           | Deletes expired privacy-minimal Supporter portal rate-limit windows.      | Hourly at `:35:30`; also available manually.                                     |
| `tide-forecast-refresh` / `weather-forecast-refresh` | Forces forecast inputs used by route forecasting.                         | Best-effort after short WSF refreshes, rate-limited by the environment.          |
| `wsf-daily-refresh`                                  | Runs daily WSF route-to-vessel inference.                                 | Daily at 04:10 server time.                                                      |
| `wsf-long-refresh`                                   | Refreshes WSF cameras, vessels, routes, and terminals.                    | Every 5 minutes.                                                                 |
| `wsf-refresh`                                        | Runs full WSF long/status/schedule refresh without notification dispatch. | Non-notifying fallback startup and manual runs.                                  |
| `wsf-short-refresh`                                  | Refreshes WSF vessel status and capacity without notifications.           | Every minute only in non-notifying fallback mode.                                |
| `wsf-short-notifying-refresh`                        | Refreshes vessel status/capacity and sends eligible notifications.        | Every minute on the singleton web process; scheduled only.                       |
| `wsf-notifying-refresh`                              | Performs full WSF cache warmup with notification-capable status refresh.  | Web server startup; scheduled only.                                              |

An operation has one persisted current-status row, not an execution history.
States are `idle`, `running`, `succeeded`, or `failed`, with sanitized result or
error text and timing/lease fields. Ordinary runs hold a 15-minute database lease.
The isolated OpenAI camera operation instead expires ten seconds before its
next five-minute boundary without renewal, so a crashed run cannot suppress
the next required scan. Its round deadline leaves thirty seconds for cleanup.
See [internal OpenAI camera operations](openai-camera-pipeline.md) for dedicated
configuration, private results and deferred model benchmarking.
Another request for a non-expired run returns the current state instead of
starting duplicate work; a stale lease can be recovered. The lease token
prevents a stale worker from overwriting a newer run's result.

The WSF operations intentionally share a single lease/status row so overlapping
startup, scheduler, and manual work cannot run at the same time. Their displayed
last-run timestamp therefore reflects the latest shared WSF activity, not a
separate per-job execution history.

Do not add shell commands, URLs, SQL, arbitrary cache keys, or unregistered
jobs to this surface. Add a named registry entry, bounded domain implementation,
and focused tests instead.

## Development detector AI diagnostics

Development detector pages recover an expired owner session through the existing
Auth0 bridge while retaining tab-local workspace state and the originating URL.
Only rejected annotation and benchmark saves are retried automatically, once,
using their original payloads. Paid AI runs, history resets, and capture actions
must be triggered again after recovery; they are never silently replayed. Owner
denials (`403`) and transient server failures do not initiate authentication.

The development Detector's **AI** tab runs a single immediate isolated camera
iteration behind owner authorization, independently of automatic enablement.
It requires the dedicated server key, explicit model, and `/prepare` endpoint;
an explicit run can incur provider charges. All history/artifact reads are
owner-only and `no-store`, not public debug endpoints. Editor **Crop preview**
uses saved canonical polygons and makes no inference call.

Diagnostic images, exact requests, sanitized responses, classifications, and
reusable state persist privately across reloads/restarts until typed **Reset
history**. The reset affects neither scheduled state nor public YOLO results.
Storage is bounded and fails closed rather than evicting evidence or replaying
uncertain requests. See [camera diagnostic operations](openai-camera-pipeline.md#development-only-diagnostics)
for filesystem ownership, quotas, reset fencing, and shutdown guarantees.

## Development detector capture runs

The development-only Detector surface can start bounded camera-image capture
runs for benchmark labeling. It is mounted only when `NODE_ENV=development`,
and every mutation remains behind the owner-admin authorization boundary. The
client cannot provide commands, source URLs, output paths, or executable names;
it can select only reviewed, detection-enabled cameras from the canonical
camera configuration.

Each run has a validated session id, per-camera image limit, time limit, and
interval. The detached recorder enforces the configured limits, deduplicates
identical camera frames, maintains an append-only raw manifest, refuses
concurrent writers for one session, and stops before the configured disk-space
floor. Active runs can be stopped through a filesystem sentinel that remains
effective if the browser closes.

Completed raw runs are not labeling data until the owner selects **Add to
labeling**. Import copies unique images into the canonical LFS-managed benchmark
frame directory and atomically adds test-frame records to the benchmark
manifest. Raw session deletion is available only after a run reaches a terminal
state and does not delete already imported labeling copies.

## Notification pause and dashboard

NWS weather advisories are read-only, demand-driven data for the route Alerts
page. The native Rust owner shares a regional snapshot across admitted route
reads; no new scheduled job or owner refresh control is registered. The legacy
Node operation returns typed unavailable without a provider call. NWS messages
never enter WSF bulletin storage, subscriptions, notification queues, capacity
forecasts or the shared service-status writer. Source failures and incomplete
or expired geographic evidence remain unavailable rather than an all-clear.
If bounded cancellation-history storage overflows, the cache retains an
`incomplete` state and stops provider reads for its lifetime. A later active
collection cannot prove a discarded cancellation irrelevant, so it cannot
automatically restore continuity. This state remains separate from ordinary
retryable provider failures.

The notification pause is a persisted global policy. The Firebase submission
boundary reads that policy immediately before every provider call, including
queued retries. Once the pause commits, queued or retried messages are
suppressed. A provider call already in flight cannot be recalled.

The dashboard is deliberately limited to:

- Global paused state.
- Cross-process aggregate queued and in-flight counts.
- Recent aggregate outcomes, including provider acceptance, failures, paused or
  unavailable admission, and unknown settlements. The dashboard retains
  aggregate activity for up to five minutes.

The persisted pause has no dashboard expiry. An unknown settlement can follow
lost custody or an interrupted transport. An acceptance counts the Firebase
request, so an owner needs independent device evidence to confirm OS display
or a tap. The dashboard avoids recipient, message, credential, and proof data.

Account alert rules and exact sailing follows fan out to every ready
installation currently bound to the account, up to 20. OS permission allows
setup. A device must also confirm receipt of the fixed setup notification
within two minutes before it qualifies for delivery. Token rotation requires
proof again. A permanent provider rejection immediately pauses delivery to that
target. The installation can prove a replacement before its idle expiry and
resume eligible, previously unsent notices within their original deadlines.
Owner support reports whether the selected account has a currently ready device
in the configured project. Existing alert rules survive migration from scalar tokens and
take effect as devices complete the new setup. Signed-in users can manage
rules before their device is ready.

Delay alerts select upcoming departures using the current clock; a cached
`hasPassed` flag alone cannot keep a morning sailing eligible. An overdue
sailing remains eligible only while fresh, in-service vessel status and GPS
identify that exact directed scheduled leg. Both upstream observation and receipt
must be within three minutes; a new receipt cannot refresh an old source row.
Missing timing evidence does not announce recovery or reset a delay threshold.
Thresholds are tracked per direction and service date, so browsing another
date cannot reset today's delay alerts. Android small notification icons and
browser badges use the monochrome Ferry FYI logo.

The current-sailing option works while signed out. A real foreground onboard
match can enroll the detecting installation for disembark and arrival notices.
The server resolves the crossing from fresh public WSF vessel, departure and
terminal data. Enrollment sends those public identifiers and continues after
the app closes. Automatic notices reach only the enrolled installation. When
the same device follows that crossing, the two sources share one delivery per
phase. A trip expires within four hours of departure. Notice lifetimes are
bounded by phase freshness, and a fresh arrival can supersede an unsent
disembark notice. Expired work is ineligible for retry.

Verified installations renew from routine use while granted. Idle expiry is
24 hours for anonymous installations and 90 days for account-bound ones.
Sign-out reconciles account detach before voluntary completion. If
authentication is lost offline, reconcile the pending detach on reconnect
before attaching another account. A previously accepted notification can
still display. Registration credentials and proof are private.

Web and installed PWA presentations depend on browser support and permission.
Apple mobile Web Push requires a Home Screen web app. Native builds require
their platform FCM configuration and iOS also requires APNs provisioning.
Ordinary suspension uses visible OS notification delivery. Physical lock,
force-stop, force-quit and OS presentation behavior require device
qualification for each provisioned platform.

For a provisioned iOS build, place the operator-supplied Firebase configuration
at the ignored path `ios/App/App/GoogleService-Info.plist`. The Ferry FYI app
target validates plist syntax and copies the file into the bundle as part of
the normal Xcode build. A malformed plist fails the build. An absent file
clears any previous bundled copy and leaves native push unsupported. The
runtime also checks the app's bundle ID before configuring Firebase.

## Public content and SEO controls

Published announcements and an enabled maintenance notice render as escaped,
server-rendered public notices. Unpublished announcements are not included in
public content. Announcement title and body are plain text, not HTML.
Live Alerts entries without a matching document seed read the same anonymous
public Alerts document for notices. Client navigation refreshes this projection
under the existing public-document refresh windows; no admin response or draft
content is used by the client.

Crawler policy is restricted to the following persisted choices:

- AI crawlers: `allow` or `disallow` for the fixed supported agent list.
- General disallow paths: `/account`, `/admin`, `/callback`, `/ios`, `/login`,
  `/logout`, and `/leaderboards/settings` only.

`robots.txt`, `sitemap.xml`, and the leaderboard section of `llms.txt` are
served dynamically before `express.static`. Each request reads the persisted
public policy, so a new dyno cannot serve a deploy-time `robots.txt` or sitemap
snapshot. Disabling leaderboard indexing removes leaderboard URLs from the
sitemap and leaderboard material from `llms.txt`, and emits `noindex,follow` on
leaderboard pages. Disabling the public leaderboard feature instead makes those
pages unavailable.

`llms.txt` itself remains source-controlled and has no admin edit endpoint.
The persisted leaderboard sharing setting is returned with public/admin content
state, but this release does not yet consume it in a public sharing route; do
not treat it as an enforcement mechanism until such a route exists.

## Ticket lookup policy

Ticket lookups are initiated only when a ticket is added, when its popup is
opened, or when the user explicitly refreshes that open ticket. Loading the
saved-ticket list does not start a bulk refresh, and there is no refresh-all
operation.

The server serializes Wave2Go lookups globally within each web process and
keeps at most 250 successful results in a shared in-memory cache for 30 minutes.
For a signed-in request, the latest successful result is also persisted by
account and ticket so another device on the same account can reuse it during
that freshness window. Anonymous lookups are not persisted. Cached responses
retain the timestamp of the upstream lookup rather than pretending a new lookup
occurred. This is a current per-account cache, not an operational lookup
history. Removing a saved ticket deletes its persisted result, and owner account
data deletion deletes all persisted ticket results for the subject.

The Ticket lookup admin screen selects one of a fixed set of truthful Ferry FYI
User-Agent profiles. Arbitrary values and browser impersonation are not
available. Saving a profile clears the in-memory result cache; persisted
per-account results retain their original freshness and expire from lookup use
after 30 minutes. If a later upstream refresh is unavailable, the last
successful account-scoped result can still be returned with its original
timestamp. The setting does not bypass a challenge, override upstream policy,
or guarantee access.

## Advertising controls

Advertising uses a persisted global switch plus one switch on each placement.
The global switch overrides every placement. Route placements are keyed by the
ordered departure and arrival terminal ids, so the reverse direction is a
separate placement with separate creative and enabled state. The home placement
has no route direction. Navigation placements are keyed by departure terminal
only (`navigation--<terminal-id>`) and shared across that terminal's destinations.
The Navigation editor selects a departure terminal, not a travel direction.
Terminal-details ads retain their route direction and appear immediately after
the page's navigation links, before parking and arrival guidance. Fare ads sit
between the standard fare comparison and the custom calculator.
Trip origins, typed addresses and precise coordinates never affect ad selection
or enter ad measurement.

The legacy public ads endpoint is intentionally empty. Server-rendered public
documents may contain the current immutable creative, while mounted clients
request a short-lived exposure envelope before recording measurements. Ad-bearing
documents use windowed origin caching with an effective-creative fingerprint
revalidated before serving or committing a fill, so global and placement
switches take effect on the next request. Browser and CDN document responses
remain `no-store`; cached documents never contain visitor exposure tokens.
Disabled and draft creative remains
owner-only. Riders see no empty ad container. The owner may see a dashed
placeholder on the home, schedule, Navigation, cameras, terminal-details, and
fare surfaces when their matching placement is empty or inactive.

Navigation ads appear below the trip form and above estimate results. They use
the existing campaign, confirmation, Supporter suppression and aggregate-measurement policy.
Navigation remains a private, noindex, client-only route: its trip inputs and
ad creative are not added to anonymous server snapshots. Newly encountered
placements default to disabled; adding the surface does not enable a campaign.

Ad creative is plain text plus one HTTPS destination URL. The server validates
bounded advertiser, headline, body, and destination fields before storage.
Every mutation uses the `save-ad-settings` confirmation action with either the
global `ads:global` target or the exact `ad:<placement-key>` target. The admin
surface does not provide arbitrary HTML, scripts, tracking tags, or image
uploads.

Every enabled creative identifies the advertiser, is labeled `Advertisement`,
links to an explanation that selection uses only the current page or route, and
provides a `Report ad` email action. Before launch, verify the advertiser
identity, destination, creative, and landing page against the assigned Google
Play and App Store age ratings. Monitor
`dev@ferry.fyi` while a campaign is active and pause a campaign immediately for
a credible policy, safety, age-appropriateness, or destination complaint.

Scheduling creates an immutable campaign snapshot with an ordered placement,
creative, HTTPS destination, start, and end. Overlapping campaigns for one
placement are rejected. Ending a campaign early is irreversible; collected
counters cannot be edited, reset, reassigned, or backfilled through the admin
surface.

Measurement stores daily placement/campaign aggregates for opportunities,
served ads, viewable impressions, and ad clicks. Placement opportunities also
roll up by their Pacific issuance hour. The owner inventory dashboard compares
every tracked placement in a selected date range, including zero-opportunity
placements, and drills into weekday and hour-of-day totals. Weekday charts use
the complete daily history; hourly charts begin with the hourly-metrics
migration and do not reconstruct earlier hours
from daily totals. One short-lived hashed exposure row suppresses duplicate
claims and is removed after expiry. It stores no account subject,
visitor/session id, IP address, user-agent history, precise location, ticket
data, or notification state. The global and per-placement ad switches suppress
delivery but not opportunity measurement. The separate
`AD_MEASUREMENT_ENABLED=false` environment switch is incident-only and creates
an explicit prospective measurement gap.

Advertiser report links use the canonical `BASE_URL` and the private
`/ad-reports/` path. The standalone same-origin page uses Ferry FYI branding
without loading the main SPA or analytics. The bearer secret is in the URL
fragment, stored only as a hash, removed from the browser location after load,
and valid until the owner irrevocably revokes it. Report responses are
campaign-scoped, aggregate-only, non-cacheable, and non-indexable. Never put
report or exposure secrets in logs, analytics, query strings, support messages,
`llms.txt`, OpenAPI, or sitemap entries. Previously issued links on the legacy
report host immediately move to the canonical path while preserving the
fragment secret. The advertiser view shows the campaign start and effective
stop time, keeps daily rows collapsed by default, and moves measurement
definitions into contextual help on each aggregate statistic. Its broad display
click-through-rate benchmark is directly comparable because Ferry FYI divides
clicks by served ads. The report preserves clicks divided by viewable impressions
as a separately identified viewable click-through rate.

Complete `docs/app-store-advertising.md` before enabling the persisted global
switch for the first production app-store advertising release. Revisit that
checklist whenever selection, measurement, data sharing, creative formats,
destinations, or ad surfaces change.

## Deliberate no-audit policy

This suite does not keep an actor/action audit history. It does not retain
confirmation values, notification delivery history, recipients, message bodies,
or an operation run log. The current operation-status row, temporary aggregate
notification status, and short-lived non-identifying token-revocation watermark
exist only to operate the service safely; they are not audit records.

When changing admin behavior, preserve this policy. If a capability needs
forensic history, obtain an explicit product and privacy decision before adding
one.

## Change checklist

When adding or changing an admin capability:

1. Mount it only below the authenticated owner composition root.
2. Require an explicit confirm-button step and server-derived action/target
   confirmation for every destructive mutation.
3. Keep production native automatic capability flags off until G010 evidence is approved.
4. Route all provider notifications through the final shared policy boundary.
5. Put public crawler, sitemap, and `llms.txt` behavior behind the persisted
   content controls before static-file middleware.
6. Keep draft/disabled advertising creative out of anonymous responses,
   preserve ordered departure/arrival keys, and keep report paths/secrets out of
   discovery, analytics, and ordinary SPA state.
7. Re-run `docs/app-store-advertising.md` before changing any advertising data,
   selection, measurement, sharing, creative, or surface behavior.
8. Update this guide, `docs/leaderboards.md` when leaderboard behavior changes,
   `client/static/llms.txt` when a public page or AI-useful API changes, and
   focused tests and migrations as applicable.

## Leave-now sailing operations

`capacity-observation-retention` is an owner-confirmed destructive operation with a
strict age boundary: only immutable capacity observations older than 400 days
are purged, in batches of 2,000 capped at 500 batches (one million rows per run).
This exceeds observed daily ingestion with headroom; inspect exhausted-budget
results and job duration if collector volume grows. It runs daily at 04:35 Pacific through the same
shared lease. Capture continues when the routing UI is disabled.

`google-routes-usage-export` exports only three SKU/month aggregate gauges, including
zero heartbeats, every five minutes and at midnight Pacific when WIF is configured.
It does not send through Auth0 SES, Firebase, or rider notification controls.
Google Monitoring owns the separately confirmed operator email channels and
threshold policies; Google Billing owns the delayed net USD 1 Actual budget.
See `docs/google-routes-operations.md` for external readiness evidence.

The server-only `GOOGLE_ROUTES_ENABLED=false` switch disables paid routing without
hiding the schedule card or stopping observation capture. Public schedules never
include raw observations, exporter credentials or rider origins.

## Ticket email import

Ticket mail has separate receive, process, send and public-setup gates, all off
until qualified. The native owner is the only mail processor; Node compatibility
has no mail route. It must not become a general relay or reuse
Auth0 email credentials. Account attribution uses a current verified email and
imports into every verified account with that exact address; direct Wave2Go mail uses the receipt's customer address, customer-forwarded
mail uses the outer author. Original delivery and ticket import have independent
states. Cloudflare receives mail and Forward Email sends customer receipts
using dedicated alias credentials; Auth0 SES remains separate. The native job
polls outbound provider state. Uncertain sends still need evidence-bound owner
reconciliation when the provider cannot prove their disposition, not blind
retries. PDF decoding retains pending numeric ticket codes, without storing page
images; raw email has bounded retention. Unsupported protection stays fail-closed.
Accepted forwarded receipts with unsupported or partial decoding queue a fixed
status reply to the authenticated outer sender. Complete receipts still pending
after an authoritative lookup finds no verified account queue verification
guidance. Provider lookup failures never become no-account notices. These replies
reuse the existing outbox, delivery reconciliation and erasure/generation fences;
they contain no receipt attachment or ticket codes. Repeated sweeps do not send
another reply for the same receipt. Development outbound sending remains off.
Render pause is independent of verified claims, existing delivery, mailbox erasure
and retention. No public image retrieval is introduced.

Owner resolution uses `POST /api/admin/ticket-email/resolve`, with an opaque
attempt and evidence reference, outcome `delivered`, `failed` or `resend`, and
explicit fixed confirmation. Resend requires `RESEND MAY DUPLICATE RECEIPT`;
other resolutions require `RESOLVE TICKET EMAIL`. The native owner check and
audited state transition are mandatory; the request cannot choose a recipient
or arbitrary message body.

See [email ticket import](email-ticket-import.md) for setup qualification,
privacy/admission limits, rollout, rollback, erased-receipt replay suppression and
native-versus-development verification. Do not publish shared-delivery setup
until a real authorized receipt proves a separate customer/billing email remains.
Do not activate a live address, IAM configuration or provider routing as a side
effect of local testing.


### Ticket import development custody

When the native development mail overlay is active, account and owner-admin
user routes must stay on the native owner (including mixed-case aliases).
Shared-tenant Auth0 account deletion and iOS identity writes are unavailable in
this mode. Use the signed-in **Erase retained development email tickets**
control to erase that verified mailbox's retained mail and pending tickets;
existing saved wallet tickets and the Auth0 account remain unchanged. The
restartable custody containers must not be removed or replaced by the Node
fallback while private mail remains. See [ticket import operations](email-ticket-import.md)
for native readiness, separate upload capacity and the default-hidden SMTP
activation gate.
