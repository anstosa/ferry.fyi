# Rust server candidate

The loopback binary links the existing Rust application library to Hyper and
Tokio. Local builds use an offline lock and private, temporary tmpfs. The
default local profile does not read production credentials. No profile
forwards API requests to Node. An explicitly configured SSR release may
start the isolated Node renderer; scheduler activation is a separate command.

```sh
python3.14 -I -B rust/runtime/launch.py --check
python3.14 -I -B rust/runtime/launch.py --check-postgres
python3.14 -I -B rust/runtime/launch.py --check-renderer
python3.14 -I -B rust/runtime/launch.py --check-provider
python3.14 -I -B rust/runtime/launch.py --check-camera
python3.14 -I -B rust/runtime/launch.py --check-unit
python3.14 -I -B rust/runtime/launch.py --require-arch x86_64 --retest-optimized
python3.14 -I -B rust/runtime/launch.py --benchmark-cold-read
python3.14 -I -B rust/runtime/launch.py --benchmark-postgres-reads
python3.14 -I -B rust/runtime/launch.py --benchmark-ssr
python3.14 -I -B rust/runtime/schema_smoke.py
python3.14 -I -B rust/runtime/boot_cadence_smoke.py
python3.14 -I -B rust/runtime/launch.py 127.0.0.1:4041
```

For a native architecture receipt, add `--require-arch x86_64` or
`--require-arch aarch64`. The launcher checks both the host and the exact
native Rust 1.97.1 toolchain before compiling. It does not cross-compile or
turn one architecture's results into evidence for another.

`--retest-optimized` tests the linked release binary with the socket, PostgreSQL,
provider, camera, and real built React renderer fixtures before running the
three benchmark groups against the same SHA-256-identified binary. It also
verifies the migration chain and the frozen Node cadence witness. It never
starts live jobs and is not a complete production workload comparison.

### Passive deployment profile

The explicit `/app/bin/ferry-server --serve-production` command binds only
the task's IPv4 loopback at `PORT`. It requires `NODE_ENV=production`,
`PROCESS_ROLE=web`, `RUN_SCHEDULER=false` and `BASE_URL=https://ferry.fyi`.
It rejects all `FERRY_LOCAL_*` overrides and starts the bundled seed and
retained React renderer before admitting its scoped database readiness probe.
Only the task's loopback sidecar supplies forwarded protocol and client address.
Plaintext direct probes do not require a proxy, but direct web traffic is
redirected. This profile is not for a direct ALB listener.

`DATABASE_URL` accepts the existing Terraform URI with both `sslmode=require`
and `uselibpqcompat=true`. The latter is stripped before opening Rust's
connection: unlike legacy compatibility mode, this command always requires
TLS verified against the configured DNS hostname and only the reviewed
`FERRY_RDS_CA_BUNDLE`. Set `FERRY_RELEASE_ROOT` and `FERRY_RENDERER_NODE`
to absolute runtime paths. The Auth0 issuer, audience, and revocation key
come from `AUTH0_DOMAIN`, `AUTH0_CLIENT_AUDIENCE`, and `AUTH0_SERVER_SECRET`.
The signed-token owner serves current-user settings and deletion, supporter
status and mutations, iOS migration, foreground and automatic leaderboards,
and owner operations from PostgreSQL. The owner route
checks the token-bound Auth0 userinfo subject and owner email, with the legacy
Management API compatibility path for a token whose userinfo is unavailable.
These adapters are scoped to their registered routes.

Address autocomplete uses the existing `GOOGLE_PLACES_ENABLED=true` and
`GOOGLE_PLACES_API_KEY` settings. Without both it returns the normal
unavailable result without a provider request. The existing minute, daily,
and process budgets apply, and no request is sent before the Pacific-month
usage attempt has committed. Sailing recommendations independently require
the configured Routes key and use live terminal/schedule state, with
accounting committed before land-only Google route calculation.

The production OTA adapter reads private S3 via the ECS task role, or the
configured HTTPS index when no private bucket is set. Frame checks use verified
HEAD requests to the canonical WSDOT and Seattle hosts. Seed-backed passive
responses advertise offline status until the active WSF pipeline publishes
successful live observations. Both classical and OpenAI detector jobs skip
unreviewed cameras; OpenAI requires dedicated enablement, key, model and
private preprocessor configuration. The Terraform candidate leaves inference
off until `rust_camera_ai_model` is set after qualification; it then binds
the detector's private `/prepare` endpoint and exposes only the dedicated
`OPENAI_CAMERA_API_KEY` from Secrets Manager. Source code and isolated
retests do not enable real inference.

The opt-in `rust-runtime` Docker target embeds the approved public RDS root
bundle supplied with `--secret id=rds_ca_bundle,src=/path/to/reviewed-rds-ca.pem`.
Pass its recorded public digest with `--build-arg RDS_CA_BUNDLE_SHA256=<digest>`
so a changed bundle cannot hit the previously installed trust layer. Build
on the intended native architecture using the usual public browser build
arguments. For a fresh Rust image, pass
`--build-arg SOURCE_DATE_EPOCH="$(date -u +%s)"`; CI supplies and records this
UTC epoch so a cached build cannot stand in for a newer horizon. The native
launcher defaults to the UTC clock when no reproducible build epoch is supplied.
Both builds require Pacific transition coverage through at least two calendar
years after the build instant. If the checked-in table falls short, the build
extends it in scratch from the reviewed IANA TZif file or fails if that source
cannot supply verified coverage. Runtime host time-zone updates do not change
the compiled table. The default `runtime` target is still Node. The passive
candidate is not a traffic-cutover authorization; remaining coverage and
operator gates are in the [cutover runbook](../../docs/rust-backend-cutover.md).

For isolated operator rehearsal only,
`--serve-production-environment-scheduler` covers the exact roster in
[`COVERED_JOBS`](src/live_scheduler.rs): WSF metadata and live status,
schedules, forecasts, fares, camera scans, supporter reconciliation,
capacity and account retention, demand inputs, shared WSF notification
submission and optional Google usage export. The active command requires
`FERRY_RUST_ENABLE_FIREBASE_SEND=1` and valid Firebase configuration; all
sends pass the final pause, recipient and token rules. The scheduler requires
`RUN_SCHEDULER=false`, plus `FERRY_RUST_SCHEDULER_LANE=covered-jobs-v9`
and `FERRY_RUST_SCHEDULER_QUARANTINE=acknowledged`. Do not set the
acknowledgment unless the previous Node and Rust owners have stopped and
their outstanding effects are reconciled. The command takes the dedicated
PostgreSQL advisory lock, waits for the takeover window and relevant lease
rows, and closes job admission on owner loss or shutdown. It polls independent
jobs concurrently, while sharing WSF's token-fenced lease and coalescing
overlapping invocations of one job. HTTP readiness does not attest to any job.
Terraform keeps this command off by default and requires an existing on-call
alarm topic to opt in. Neither the option nor the local fixtures qualifies
real providers or authorizes a cutover.

### Development scheduler

On the local HTTPS development origin, `FERRY_LOCAL_ENABLE_SCHEDULER=1`
starts the Rust scheduler. It requires the WSF seed, the development
`WSDOT_API_KEY`, and a loopback database marked with the comment
`ferry-runtime-development-v1`. Keep the Node scheduler stopped.
The development runtime uses the same owner lock and leases as the live
scheduler, but only refreshes WSF data, forecasts, weather and tides. If
the camera line cache is enabled, it scans reviewed cameras using the
loopback detector on port 8001. Notification sends, OpenAI calls, billing
reconciliation, usage export and periodic data cleanup are not installed
by the development scheduler. Unset the flag and restart to go passive.

Set `FERRY_LOCAL_ENABLE_FARES=1` to enable on-demand fare catalogs and quotes
on the HTTPS development origin. This uses the same marked loopback database
and development `WSDOT_API_KEY` for official WSF fare data. It is independent
of the scheduler and does not start purchases or periodically refresh fares.

For owner administration on the same HTTPS development origin, set
`FERRY_LOCAL_ENABLE_ADMIN=1`. The marked development database and the normal
signed Auth0 owner checks are required. Admin-triggered refreshes stay within
the existing development scheduler's allowed operations.

Set `FERRY_LOCAL_ENABLE_INTEGRATIONS=1` on that marked development database to
enable first-party ads and foreground leaderboard check-ins, read-only
Wave2Go lookups, and Google Places/Routes with the existing Google switches,
credentials, budgets and rate limits. Firebase requires a separate `-dev` project and
matching service account, remains subject to the notification pause and final
recipient rules, and is not installed on the development scheduler. RevenueCat
accepts only signed sandbox webhooks and does not enable production billing.
This opt-in does not enable native background enrollment or OpenAI scans.

OTA manifests are independent of the integrations switch. To read the public
index on the dev HTTPS origin, set `FERRY_LOCAL_OTA_RELEASES_URL` to the
repository's `OTA_RELEASES_URL` variable. This never imports private ECS
credentials and defaults to the development channel.

### Release qualification and benchmarks

The [native verification workflow](../../.github/workflows/rust-candidate.yml)
runs on pushes to `release/rust-candidate`, independently retests x86-64 and
ARM64, and builds the two release images on native ARM64 after both checks
pass. It does not publish to a registry or deploy. The Actions run retains the
build-only OCI archives and an independent manifest-digest receipt for 14
days. Use the manifest digest, not the archive checksum, when importing the
exact images into a registry for a later approved rehearsal. The rollback
pin comes from the running legacy ECS task, not a rebuilt Node image or the
mutable `latest` tag. For editorial pages, the deployment profile preserves
`RELEASE_VERSION` and the optional canonical UTC `RELEASE_CREATED_AT`
independently from the renderer artifact hash.

`--benchmark-cold-read` links an optimized candidate and compares the live
loopback `/api/terminals/bulletins/freshness` read with the current Node
controller and its middleware, without booting the legacy scheduler. It
requires GET and HEAD status, body and stable-header parity before using
equal warmups and alternating keep-alive samples. It prints binary and
source fingerprints, absolute p50/p95/p99, and sampled CPU/RSS for both
owner processes. This is one controlled read without database, renderer
or job work, not the frozen full-process baseline or an app-wide speedup.
`--benchmark-postgres-reads` compares anonymous feature flags and a terminal
leaderboard, using the same seeded, migrated PostgreSQL database for both
implementations. `--benchmark-ssr` compares warmed `/about` requests over
HTTPS using one built React artifact. It checks the rendered page after
normalizing only the separate render clocks and release identifiers and
accounts for the retained Node renderer separately. The warmed measurement
does not isolate the cost of a renderer round trip.

The cadence smoke runs the existing exact-byte Node witness in read-only,
egress-denied containment. It accepts only the original package or the
exact appended renderer build and requires all 21 recurring registrations
across 32 profiles. It does not launch jobs or prove Rust scheduler parity.

### Paired local results

The November 30 optimized x86-64 retest used an AMD Ryzen 9 7940HS, 16
available logical CPUs without pinning, Rust 1.97.1 and Node 24.16.0. The
same binary passed isolated HTTP, production startup, PostgreSQL, provider,
camera, browser, schema and cadence checks before timing. Each workload
passed GET/HEAD parity, ran 20 warmups and then 200 alternating keep-alive
GETs per owner.

| Workload | Node p50 / p95 / p99 (ms) | Rust p50 / p95 / p99 (ms) | Rust p95 change |
| --- | ---: | ---: | ---: |
| Bulletin freshness (in memory) | 0.598 / 0.761 / 1.022 | 0.432 / 0.514 / 0.590 | 32.5% lower |
| Public feature flags (PostgreSQL) | 3.179 / 4.600 / 5.460 | 2.537 / 2.978 / 3.119 | 35.3% lower |
| Terminal leaderboard (PostgreSQL) | 7.055 / 9.027 / 10.802 | 7.612 / 9.356 / 10.201 | 3.6% higher |
| Warm About SSR (TLS) | 0.872 / 1.450 / 2.295 | 0.659 / 0.922 / 1.087 | 36.4% lower |

Leaderboard p50 and p95 were higher, despite lower sampled web-owner CPU.
Sampled web-owner CPU was Node/Rust 80/0 ms, 390/100 ms, 630/180 ms, and
120/40 ms in table order. The SSR Node baseline peaked at 271.7 MiB RSS;
the Rust owner and retained Node renderer peaked separately at 25.9 and
99.5 MiB. These are process-lifetime peaks, including Node's source loading,
not production memory sizing. CPU sampling resolves 10 ms ticks and excludes
PostgreSQL. The series does not measure concurrent throughput, scheduler
interference, live providers, or ARM64. The run's Rust binary SHA-256 was
`1601df4dd3890d732233f0a7e267acc6baf1be3dc23e273c82479a5f4092f663`.
Its 271-file native and renderer package was 81,572,609 bytes, SHA-256
`a2fa899c562e7afd3b5fd0d6e4720161cf95455d2b7ca7ed79f8cbc16dfa58d2`.

### Forecast calculation

Run `python3.14 -I -B rust/runtime/forecast_benchmark.py /path/to/optimized/ferry-server`
to compare both forecast worker bodies with the same migrated PostgreSQL 16
fixture. The batch calculates 48 sailings over four directions using 4,992
synthetic historical crossings, with demand-shock shadow mode and the
capacity-reporting gate on. Each time includes database queries, row decoding
and calculation. It excludes worker launch, scheduling, and real provider
latency. Both workers warm the holiday cache using an empty synthetic
provider response before measurement.

| 30 alternating pairs after eight warmup pairs | Median | p95 |
| --- | ---: | ---: |
| Current Node forecast worker body | 1,564.219 ms | 1,675.818 ms |
| Optimized x86-64 Rust forecast worker body | 64.097 ms | 72.285 ms |

Rust cut median wall time by 95.9% (24.4× speedup; 1.503 seconds saved per
paired batch at the median). All 48 forecasts matched on the projected estimate, including
capacity, source, sample count, probability, and explanatory factors; the
probability comparison allows only floating-point roundoff. Normalized
Node result SHA-256:
`24239818a00f31b8baf2773f483eee4c641c6c9bfe71be16f9b7f725eaa919b8`.
Rust binary SHA-256:
`c880adcc1aa8e113831354dcf210216e4611f6d5772b505b5a583a2dae1a4d81`.
This is the seeded batch's wall time, not production job throughput.

The separate, no-network demand-shock benchmark uses 5,110 history rows,
16 base samples, and 48 adjustment targets. It verifies all 48 results
bit for bit before timing. These phases use a different fixture and should
not be added to or subtracted from the PostgreSQL result above.

| Pure demand-shock phase, 30 samples after five warmups | Node median / p95 | Rust median / p95 |
| --- | ---: | ---: |
| Build the history index | 46.737 / 59.584 ms | 1.317 / 1.586 ms |
| Calculate all 48 adjustments with the index reused | 15.767 / 21.423 ms | 1.911 / 2.712 ms |

Reproduce with `python3.14 -I -B rust/runtime/forecast_demand_benchmark.py --time`.

A separate cache-disabled debug diagnostic called the same built About
renderer directly and across a pipe (64 calls per process). Direct Node
artifact p50/p95 were 1.427/2.665 ms; the framed exchange including Node
rendering was 2.816/3.943 ms. This does not time full HTTP or isolate pipe
cost. Use `python3.14 -I -B rust/src/supporter_source_library_check.py
--sample-application-renderer-bridge` to repeat it.

The connected routes include health and readiness, OpenAPI, security.txt,
Android App Links, automatic OPTIONS where the typed router can answer
without effects, and ordinary API parser and fallback responses. The
transport accepts bounded request bodies, feeds complete frames to the
existing Rust body owners, and only then allows keep-alive. The ordinary
JSON adapter accepts the installed parser's UTF labels with identity, gzip,
zlib-wrapped deflate, Brotli, and Zstandard. The wire and decoded-byte limits
still apply and Zstandard history is capped at 1 MiB. The native automatic
boundary still rejects compressed candidates before parsing.
The remaining handoffs return unavailable rather than running incomplete
operations or silently serving stale data.

To exercise database readiness against a disposable local PostgreSQL server,
set `FERRY_LOCAL_DATABASE_URL` in the launcher's environment. The URL must
specify one numeric loopback host, user, database, and an explicit
`sslmode=disable` or `sslmode=require`. With TLS required, set
`FERRY_LOCAL_PG_CA` to a PEM CA that verifies the database's IP identity.
`FERRY_LOCAL_PG_NODE_TLS=1` is an alternative for reproducing Node's legacy
certificate behavior on loopback: encryption remains mandatory, but the CA
and server identity are not verified. It is not a production setting.
Without it, `/readyz` remains unavailable. With it, concurrent probes share
one bounded `SELECT 1`, cache the result, and reuse one session only after
successful completion. The check suite
uses the real PostgreSQL client with a loopback protocol fixture, not a live
database by default. The optional `--check-postgres` test also runs a disposable
PostgreSQL server from an already cached local `postgres:17-bookworm` image.
It uses loopback and temporary in-memory storage, does not pull an image, and
removes the fixture on exit. It applies the four checked-in feature migrations
before exercising the Rust route. It also checks required TLS, CA verification,
and the legacy Node compatibility mode on real PostgreSQL sessions.
Write-bearing one-shot diagnostics require the fixture database's explicit
provenance marker as well as its name. A same-named unmarked database
cannot run the diagnostics.

For local HTTPS, supply both `FERRY_LOCAL_HTTPS_CERT` and
`FERRY_LOCAL_HTTPS_KEY` as PEM files. `FERRY_LOCAL_PRODUCTION_HTTP=1`
enables the existing production HTTP rules, including plaintext redirect and
HSTS for actual TLS. The listener never uses forwarded headers to infer TLS.
`--check-postgres` also exercises these rules with ephemeral HTTPS certificates.

The separate schema smoke test uses a cached `postgres:16-bookworm` image.
It applies all 57 current migrations and compares the real catalog's columns,
constraints, indexes and triggers against the historical fingerprint. It
temporarily restores the historical fixture marker inside a rolled-back
transaction to verify exact equivalence, not just the 169-relation count.

To turn on the anonymous `GET` and `HEAD /api/features` route, additionally
set `FERRY_LOCAL_ENABLE_FEATURES=1`. **Only use this against a disposable local
database with the feature migrations applied.** The original find-or-create
semantics can insert missing feature rows. Readiness alone does not enable
these writes. The route uses the existing typed SQL, performs both independent
flag reads, and reserves separate capacity for the out-of-transaction
conflict reread. To exercise authenticated `GET` and `HEAD /api/features/me`,
also use `FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE=1` with real local HTTPS
and `FERRY_LOCAL_PRODUCTION_HTTP=1`. The database must have the feature
and revocation migrations and the disposable marker. Set
`FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT` to the numeric loopback issuer address
and `FERRY_LOCAL_AUTH0_FIXTURE_CA` to its trust root. This exercises the
synthetic issuer's signed access token, DPoP proof, and stored revocation
before checking the user's flags. No other private HTTP route inherits that
authority.

Set `FERRY_LOCAL_ENABLE_PUBLIC_LEADERBOARD=1` in addition to local
features and the leaderboard and supporter migrations to enable anonymous
terminal and vessel ranking GET/HEAD. The same public feature owner runs
before period validation and private ranking storage. The physical test
compares grouped rankings, hidden profiles, anonymous labels and
authority-scoped supporter badges with Node. No subject identifiers are
sent in the response.

The same disposable PostgreSQL check drives the scheduler lifecycle over a
real advisory lock: passive web, contention, explicit quarantine, backend
loss, explicit takeover, and draining before release. It prepares but does
not register a scheduler source, run an effect, or contact a provider.
Together with `--check-provider`, the suite runs one admitted tide forecast
refresh under the real PostgreSQL advisory owner and operation lease. It
confirms that duplicates and a lost owner cannot initiate another loopback
provider request and that an expired token cannot finish its replacement.
This does not register the production schedule roster.
An independent migrated operation-row check verifies busy admission,
extension, expiry equality, stale-token rejection, finish and rollback.
The one-shot forecast check runs the typed crossing estimator on a
separate bounded CPU lane and verifies admission and shutdown without
starting the forecast scheduler or opening application storage.

Set `FERRY_LOCAL_ENABLE_CONTENT=1` to enable the persisted crawler policy
used by `/robots.txt`. It reads both the configured public site control and
the published announcement projection. It preserves the source
find-or-create behavior for a missing singleton, including the conflict
reread. Enable it only against a disposable database with the corresponding
public-content migrations.
`/llms.txt` additionally needs the release's file and the enabled public
feature database adapter to apply the stored leaderboard indexing policy.

Set `FERRY_LOCAL_ASSET_ROOT` to the built public distribution directory
(normally `dist/client`) to serve files. Launch against an immutable release
directory; the process holds its identity across directory renames. It does
not follow symlinks or open special files. Delivery retains static route order,
cache validators, HEAD and byte ranges, and streams the selected file window.
The static middleware can encode gzip and deflate; Brotli is not enabled on
this transport.

To exercise fixed-document SSR, build the client, SSR artifact, and server
with `yarn build`, then set `FERRY_LOCAL_RENDERER_RELEASE_ROOT` to the
absolute built `dist` directory and `FERRY_LOCAL_RENDERER_NODE` to the
absolute real Node 24 executable. Do not also configure
`FERRY_LOCAL_ASSET_ROOT`: SSR and assets must use the same immutable release.
The fixed pages and request-neutral 404 under the `ferry.fyi` host need no
live service reads. Set `FERRY_LOCAL_SSR_HOME_NO_ADS=1` to also render Home
with the terminal seed, content and feature adapters enabled. This matches
the legacy `AD_MEASUREMENT_ENABLED=false` branch and does not read the ad
store. A test with `--check-renderer --check-postgres` compares the full
Home snapshot with Node and hydrates the release in Chromium. The renderer runs
with an allowlisted environment, bounded heap/pipes, startup identity checks,
and process-group custody. These are local opt-in paths and do not start the
web application or a new listener in the renderer process.

The renderer check stages the native executable, public client output,
pure SSR entry and renderer protocol wrapper into a bounded package. It
excludes the legacy server, Sequelize, migrations and Node application
dependencies. The test boots this staged layout and attempts a symlink
injection and receipt tamper. This is a native Linux package smoke, not an
OCI image or a release qualification.

Set `FERRY_LOCAL_SSR_LEADERBOARDS=1` together with the local leaderboard,
terminal seed, content, feature and renderer options to enable leaderboard
documents. Their public feature and content policy run before directory or
ranking reads. Terminal and vessel labels come from the existing cache
owner, and ranked details reuse the privacy-filtered public SQL service.

The bulletin freshness route exposes an empty publication timestamp until
a real live publication. `--check-provider` tests the typed WSF HTTPS port
against a disposable TLS fixture: WSDOT's hostname, encoded targets,
certificate rejection, the shared header/body deadline, and a bounded
response body. The vessel metadata probe also exercises the actual decoder,
cache marker skip, rejected payload and recovery on the same model object.
The same verified transport exercises Open-Meteo hourly weather and NOAA
tide predictions with their exact queries and typed normalizers. A synthetic
Auth0 fixture checks discovery, exact-scope key selection and signed claims
without opening an HTTP authentication path. The DPoP fixture compares
signed P-256 proofs, method and URL binding, token and key thumbprints,
timestamp limits and invalid signatures with the installed Node middleware.
These checks never contact the
named providers or start a scheduled job.
The combined PostgreSQL/provider run exercises the whole application
authorization guard with a synthetic RS256 access token, an independent
ES256 proof and the persisted HMAC watermark. A valid proof cannot revive
a token whose issued-at time is at the revocation cutoff.

The OpenAI camera fixture compares the actual grouped camera request with
the Node provider and validates the strict response shape, token counters,
wire bounds, error responses, and no retry. Only a synthetic dedicated key
and preprocessed fixture bytes are used. This check does not enable a
live camera fetch, diagnostic route, model benchmark, or scheduled scan.

The PostgreSQL suite also exercises the NOAA and Open-Meteo bulk upserts,
exact conflict columns, nulls and atomic rejection. Fractional fetch
times round to integer seconds as in the installed Sequelize models.
Run `--check-provider --check-postgres` to drive each actual refresh through
verified TLS fixtures and migrated PostgreSQL: one NOAA station request
persists four rows across two terminals, and one Open-Meteo terminal
request persists two sparse forecast hours. Immediate repeat requests
skip inside the existing TTL. No scheduler is registered. The same
combined suite drives typed Google Places after committing monthly usage in
PostgreSQL. Received status codes settle usage even when the body later
fails; a header timeout stays unresolved. Threshold tests retain only
local evidence and do not send provider notifications.
Set `FERRY_LOCAL_ENABLE_PAID_PLACES_FIXTURE=1` with the marked database,
`FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_ENDPOINT`, and
`FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_CA` to exercise the exact
`POST /api/sailing-recommendations/address-suggestions` HTTP boundary.
Invalid input cannot open a provider attempt; accepted input opens one
counted attempt before transport. It uses a synthetic key and cannot run
either sailing-recommendation route or contact the real Google endpoint.

RevenueCat checks compare exact-byte signatures and minimal envelope
projection with Node, then drive signed raw bytes into the migrated inbox.
The suite verifies durable deduplication, collision rollback, target and
reconcile records, and acknowledgement ordering. The local listener accepts
synthetic sandbox webhook POSTs only when
`FERRY_LOCAL_ENABLE_REVENUECAT_SANDBOX_FIXTURE=1` and the database is
marked disposable. It does not enable production credentials or run the
external reconciliation worker. The physical JSON
decoder's depth and Unicode representation are bounded; the fixture
comparison is not a full pathological-input parity claim.

Set `FERRY_LOCAL_OTA_S3_FIXTURE_ENDPOINT` and
`FERRY_LOCAL_OTA_S3_FIXTURE_CA` to enable the fixture-only
`POST /api/ota/manifest`. The test checks the signed, certificate-verified
S3 release index, its checksum and valid-only cache, and the raw OTA
response. The adapter uses fixed synthetic AWS credentials and does not
load task-role credentials or contact S3.

Set `FERRY_LOCAL_ENABLE_WSF_SEED=1` with a disposable database that has the
terminal-location migration to serve the bundled terminal directory and
detail routes and the initial vessel directory and snapshot. An isolated
cache lane hydrates the actual checked-in seed,
publishes its camera and route relations, and applies saved dock positions
through the read-only PostgreSQL adapter. With the content and feature
adapters enabled, `/sitemap.xml` reads the same cache and the current
database indexing controls. These are seed-backed until live refresh
providers are connected. Regenerate the bounded seed normalization catalog
after changes to the canonical bundled data:

```sh
node scripts/generate-wsf-seed-catalog.mjs --write
node scripts/generate-wsf-seed-catalog.mjs --check
```

Set `FERRY_LOCAL_ENABLE_HISTORICAL_SCHEDULE=1` with the terminal seed and
the corresponding crossing migrations to serve persisted completed dates.
The fixture matches the legacy server's UTC WUID formatting; the service-day
interval itself uses the Pacific 03:00 boundary. Cache-only schedule POST
uses the actor's current cache with no SQL history or provider permission.

Set `FERRY_LOCAL_ENABLE_CAMERA_LINE_READ=1` to enable the cached-only public
camera line read. It uses only enabled and reviewed cameras with saved allowed
areas. This local cache starts empty and has no detection producer. The
`--check-camera` suite compares its response with the legacy public camera
service without making detector calls.
For live `GET` and `HEAD /api/cameras/frames` on the local HTTPS development
origin, set `FERRY_LOCAL_ENABLE_CAMERA_FRAME_READ=1`. This enables only
verified metadata checks against the known WSDOT and Seattle camera hosts
and does not require the scheduler or the detector. For offline tests, set
`FERRY_LOCAL_CAMERA_FRAME_FIXTURE=1` and configure its
`FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT` and
`FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA` for a loopback TLS fixture. The Rust
tracker uses the bundled camera URLs, exact in-flight coalescing and its
existing cache interval. It makes only HEAD requests, does not download
images or follow redirects, and verifies the configured provider identity.
This reads frame status; it does not change reviewed-camera detection policy.

The Rust development camera owner is separate from the production task. It
can read/edit the saved camera documents, preview only the saved polygons,
and retain isolated manual AI runs. For the signed local development origin
`https://dev.ferry.fyi`, use `FERRY_LOCAL_ENABLE_DEVELOPMENT_HOST=1` to serve
browser requests for that exact hostname with local HTTPS. Preserve `Host`
on the tunnel's upstream hop. To enable signed camera tooling, explicitly set
`FERRY_LOCAL_ENABLE_CAMERA_OWNER=1`,
supply the local HTTPS certificate and numeric-loopback PostgreSQL URL plus
the normal Auth0 settings, and enable crop previews with
`FERRY_LOCAL_ENABLE_CAMERA_CROP=1`. To enable the AI tab's run and history
operations, set `FERRY_LOCAL_CAMERA_AI_STORE` to a dedicated private directory.
An exclusive marker prevents reuse of another directory or the legacy Node
store. All retained images, prompts, sanitized responses and classifications
remain until the owner confirms Reset History; no silent eviction is used.
A manual run requires the three dedicated OpenAI settings but never changes
the automatic scheduler state. Fixtures use the signed synthetic issuer and
pinned loopback cameras, detector and OpenAI peer; they cannot use live keys.

The native `--probe-ready` command contacts only the supplied numeric
loopback endpoint and never starts the listener, renderer, or scheduler.
The PostgreSQL check exercises that exact command before and after the
database probe completes. It also compares standalone token revocation
watermarks with the existing Node owner without admitting authenticated
HTTP requests. The PostgreSQL TLS fixture verifies query cancellation in
both plaintext and verified TLS, requires the original query's cancellation
SQLSTATE, and checks that the canceled session cannot return to the pool.

Set `FERRY_LOCAL_OPERATION_TELEMETRY=1` to emit completed ordinary API
operation counts on shutdown. These records carry the operation manifest
version, canonical operation ID, status and count; they carry no request
headers, paths, queries, subjects or bodies.

This candidate is not qualified for production traffic. Remaining
private and mutation routes, provider and job adapters, and dynamic SSR
routes still require physical integration. The listener rejects
non-loopback addresses and handles SIGINT/SIGTERM by closing idle
connections, stopping keep-alive admission and settling active transfers
within a bounded connection drain.
See [the cutover runbook](../../docs/rust-backend-cutover.md) for its separate
approval and rehearsal gates.

### Ticket email

Inbound Wave2Go receipts remain disabled by default. Production receive
requires the qualified, acknowledged native mail scheduler so accepted
receipts always have a retention owner even when parsing or sending is
paused. The separate PDF service renders only qualified PDFs and reads their
CODE128/QR barcodes; no text or OCR extraction occurs. Preserve the replay secret during rollback so existing
erasure and suppression remain available. See the
[ticket email runbook](../../docs/email-ticket-import.md) for the individual
gates, private provider configuration, and production qualification.

The browser PDF upload is a synchronous authenticated wallet import at
`POST /api/tickets/import-pdf-v1`, gated by `TICKET_PDF_UPLOAD_ENABLED=1` and a
separate `TICKET_PDF_UPLOAD_URL` decoder. Known legacy `/parse` and `/render-v1`
configuration normalizes only to the fixed private `/decode-v1`; no text
extraction fallback exists. The old public `/api/tickets/parse-pdf` returns 410.
After rechecking the session under the deletion fence, the route adds each
decoded code to the caller's wallet in one transaction and returns 200 with the
saved `tickets`, the `added` count, `pageCount` and `partial`. Neither the PDF
nor page images are stored. Mail receipts publish their numeric barcodes as
pending receipt codes, which the verified mailbox claim imports into the wallet.
`TICKET_EMAIL_RENDER_PAUSED=1` narrows decoding while verified claims, erasure,
prior delivery and raw retention continue under the existing physical owner.
Separate fixed maintenance/render slots prevent a held decode from occupying
future maintenance ticks. Existing account/mailbox erasure covers pending codes.
See the updated [ticket import contract](../../docs/email-ticket-import.md).

On the development HTTPS origin, the existing development scheduler can
own mail admission, parsing, retention and verified account claims.
Explicitly configure `FERRY_LOCAL_ENABLE_TICKET_EMAIL=1`,
`TICKET_EMAIL_SCHEDULER_ACK=1` and the development-only ingress and replay
secrets on the marked development database. Enable admission and processing
with `TICKET_EMAIL_RECEIVE_ENABLED=1` and `TICKET_EMAIL_PROCESS_ENABLED=1`,
using the installed absolute classifier path and loopback parser URL. Signed
Auth0 account and Management API configuration is required. Do not route
production mail here or install a real Forward Email password: development
has no outbound capability. Development mail also refuses account deletion
and identity migration writes in the shared Auth0 tenant. A signed-in,
verified user can erase development mail custody with an empty JSON POST
to `/api/user/tickets/email/erase`. This leaves already-imported wallet
tickets and the Auth0 account intact. Leave scheduler custody enabled while admitted development
mail is retained.

### Ticket email fixtures

`python3.14 -I -B rust/runtime/ticket_email_smoke.py` runs the bounded mail
admission, replay, erasure, and retention checks against a fresh disposable
PostgreSQL schema. For the synthetic TLS/MIME/PDF/identity round trip, add
`--python /absolute/path/to/parser-test-venv/bin/python --parser-port PORT`
with the test dependencies and a **loopback-only** PDF service as described in
[`ticket-email-runtime/README.md`](../../ticket-email-runtime/README.md).
`--binary /path/to/ferry-server` reuses an already built linked native binary.
These commands do not touch the live mailbox, Forward Email, or real Wave2Go receipts.

### Forward Email outbound provider

The ticket sender uses only the fixed Forward Email HTTPS API with the generated
`tickets@ferry.fyi` alias password in `TICKET_EMAIL_FORWARD_EMAIL_PASSWORD`.
Cloudflare inbound authentication and raw MIME receipt handling are unchanged.
No ticket-specific SES, SNS or SQS capability is used; Auth0 SES is separate.

Read-only polling correlates the persisted provider ID or deterministic
per-attempt Message-ID, the exact original envelope and recipient. A missing
record does not prove a failed send and never triggers automatic resubmission.
Provider `sent` plus matching recipient acceptance means the recipient's SMTP
server accepted the message, not that the customer read it or saw it in an inbox.
A credential rejection preserves pending work with a bounded provider-wide
cooldown, while ambiguous outcomes remain explicitly recoverable. Accepted but
unresolved provider work stays within the raw-retention and operator-recovery
boundaries in the runbook. See `ticket_email_forwardemail.rs` tests for the
verified loopback HTTPS submission and status fixture; no live provider account
or credentials are used by unit tests.
