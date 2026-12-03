# ADR: Rust ownership, renderer boundary, migrations and foundations

**Status:** Proposed for Ralplan cycle-3 review
**Decision scope:** final backend architecture; no production activation

## Context

The current Node process combines Express ingress, policy middleware, Sequelize, API controllers, SSR composition, in-process caches, startup hydration, providers and scheduled/direct jobs. `RUN_SCHEDULER=false` is not isolation: it still seeds and starts fallback/background work. The retained renderer and benchmark oracle therefore must not boot `server/server.ts`; the legacy full server may exist only as a cold rollback image that is never co-running as an API/job fallback.

## Decisions

### D1. Rust owns ingress, API, static delivery and scheduled work

A single Rust backend process owns listening sockets, HTTP parsing/routing, policy, static/discovery documents, APIs, PostgreSQL, providers, jobs, notifications, readiness/drain and telemetry. Routes use an explicit table generated/checked against canonical TypeScript operation metadata. No general web framework is used.

There is no permanent Node API/jobs sidecar or request fallback to legacy handlers. The prior Node release is only a cold rollback image during an approved cutover.

### D2. Node is a pure renderer child

Rust supervises a long-lived Node 24 child using versioned, bounded, length-framed data-only IPC based on `PublicSsrRenderDocumentInput` and `PublicSsrRenderDocumentResult`. Rust owns route/canonical resolution, public services, snapshots/validation, cache/revalidation, release metadata, policy, statuses/headers and fallback. Node loads the React artifact and assembles HTML only.

The child:

- starts from a fresh entry that does not import `server.ts`, `composition.ts`, models, providers or schedules;
- gets a cleared/allowlisted environment with no DB/provider credentials;
- has bounded frames/queue/concurrency/deadline/output;
- completes a version/build handshake before readiness;
- uses stdin/stdout only for length-framed protocol bytes; frame parsing is independent of pipe chunk boundaries, and Rust drains/writes both directions without blocking HTTP workers;
- sends sanitized line logs only to a separately and continuously drained stderr pipe; renderer code/tests forbid stdout logging;
- inherits no listening, database, provider or unrelated descriptors; Rust closes unrelated descriptors, strips `NODE_OPTIONS`, supplies a minimal environment and passes a measured `--max-old-space-size` ceiling within the aggregate task budget;
- runs in its own Linux process group. Shutdown closes render admission/stdin, waits for bounded drain and stdout EOF, then signals and, if needed, force-kills the whole group and waits/reaps the child plus pipe tasks; a signal alone is not proof of descendant or stdio termination; and
- uses bounded restart/backoff while Rust preserves current 200/301/404/503/fallback semantics.

The child process is a code/data/credential boundary, not an OS network-security sandbox: in Option A it shares the task network namespace. CI statically rejects network/DB/provider imports and test hooks reject socket attempts; production supplies no corresponding credentials. If hard network isolation, fault/resource tests or p99 require a stronger boundary, a Unix-socket renderer sidecar is the measured contingency; its infrastructure change requires separate authorization.

### D3. Preserve schema and migration history

All historical Sequelize migrations and their JS runtime remain intact in a separate one-shot migration target/image. The Rust web image neither ships Sequelize nor uses Node for API/jobs. Deploy ordering stays migrate-and-verify before replacement. Rust checks schema compatibility but does not rewrite history.

Rollback is image-based and schema-aware: capture old/new digests and schema/migration state, never automatically down-migrate, and restore an old image only when compatible.

### D4. Manual SQL over a low-level PostgreSQL client

No ORM/query builder. Reviewed SQL and explicit row mapping preserve JSONB, bigint/safe-integer boundaries, UUID, double/finite behavior, timestamp/date-only/timezone semantics, triggers, `ON CONFLICT`, CTEs, DB-current-time, table/row/advisory locks, `FOR UPDATE SKIP LOCKED`, transaction order and current pool behavior. Query count, plan and lock behavior are parity evidence.

Production TLS behavior is preserved for compatibility. Later certificate-verification hardening is a separate approved behavior change.

### D5. Web readiness and scheduler leadership are independent

The Rust process implements this state machine:

| State | Web admission / health | Scheduled-work behavior | Transition |
|---|---|---|---|
| `BOOTING` | not web-ready | no startup, direct, fallback or scheduled work | validate schema/artifacts/renderer, then passive |
| `WEB_READY_SCHEDULER_PASSIVE` | API/static/SSR, including normal request-driven behavior, may serve; target container stability check is healthy | no startup/direct/fallback/scheduled callback or scheduler-originated provider effect is initiated; an active-desired Rust revision may wait for the owner lock | acquire dedicated-session owner lock only when desired active |
| `SCHEDULER_ACTIVE` | web-ready independently | admits startup/direct/scheduled work under existing inner leases/fences | lock/session loss, drain or shutdown |
| `SCHEDULER_LOST` | remains web-ready if web dependencies are healthy; emits separate scheduler-degraded status/alert | atomically closes new scheduled-job and scheduler-originated provider-call admission; already handed-off external calls may be unknown; this process never auto-reacquires | bounded alert/escalation followed by operator/workflow task replacement or shutdown after drain |
| `DRAINING` | stops new web admission according to lifecycle policy | stops job admission, bounded-drains tracked work, closes DB/renderer | exit |

Scheduler leadership never controls target web readiness, so a new Rust task can become web-ready while an old Rust task owns scheduling; the planned replacement cannot deadlock on the lock. This is a **target-policy requirement**, not a live-state claim. Repository configuration has desired count one, no default-topology ALB and no explicit rolling percentages; official ECS defaults would permit 100%/200% overlap, but ignored local tfstate is stale and no live AWS query was made. The configured web check is unconditional `/healthz`; it starts the essential Cloudflare Tunnel sidecar. `/readyz` is currently only a post-admission semantic smoke for init/drain/DB, and listen precedes scheduler start. P1 read-only discovery freezes/revalidates these facts; P2 may persist target metadata only after the baseline gate. Before Rust activation, task definition/runbook align tunnel admission with scheduler-independent web readiness: keep `/healthz` as the compatible liveness response, make essential web health use `/readyz` (or a byte-equivalent loopback web-readiness command), keep cloudflared dependent on that health and verify no tunnel starts first. `/readyz` continues to exclude scheduler leadership. Scheduler state is a separate metric/protected status. Deploy stability plus smoke verifies the order; stale data keeps current stale/unknown semantics.

Green web health in `SCHEDULER_LOST` intentionally says only that API/static/SSR can serve; it never represents job health. P9 sets and tests a bounded alert-to-operator/workflow replacement response, while the lost process remains fail-stopped for scheduling.

A dedicated PostgreSQL session advisory lock coordinates **lock-aware Rust releases** and is automatically relinquished when its DB session ends. Existing operation leases, shared WSF lease, fixed slots, tokens and dedup remain inner controls. The initial switch never assumes an old Node image honors the lock.

### D6. Initial activation and rollback: approved cold serial maintenance

The first Node→Rust activation uses a future explicitly approved maintenance window and accepts measured web/scheduler gaps; zero downtime is not claimed:

1. Capture the old Node image/task definition, schema/migration fingerprint, task/process evidence, current operation leases and observable in-flight provider work.
2. Scale the unpatched Node service to zero. Wait for ECS running/pending counts to reach zero, the 25-second drain deadline, DB sessions to disappear and process-tree evidence to confirm termination. No Rust task overlaps it.
3. Start the same Rust image in `WEB_READY_SCHEDULER_PASSIVE`. Restore/verify API/static/SSR while every startup/direct/fallback/scheduled path remains disabled.
4. Honor existing operation leases and effect-family quarantine covering the maximum current request/retry uncertainty window for calls that may have crossed an external boundary. Record downtime, skipped/missed invocations and freshness impact; do not invent catch-up behavior.
5. Roll from passive Rust to an active-desired Rust task definition. Passive and active-desired Rust may overlap because neither initiates jobs until exactly one owns the lock. Observe `SCHEDULER_ACTIVE` before ending the window.

Rollback is symmetric and cold with respect to unpatched Node:

1. Roll active Rust to passive Rust; passive becomes web-ready, active closes admission/drains/stops, and lock/session/lease/quarantine evidence is collected.
2. Scale passive Rust to zero and confirm every Rust process/DB session is gone.
3. Start the captured schema-compatible Node image alone. It may begin its legacy startup/background behavior only after Rust is absent. Because unpatched Node cannot enforce Rust quarantine, the workflow first completes the provable wait/manual reconciliation. An earlier restart requires separately recorded manual risk acceptance for unknown or duplicate external outcomes. Record the second web/scheduler gap.

If rollback occurs before activation, scale passive Rust to zero before Node starts. Future Rust→Rust replacements may use passive-wait/acquire after the previous active task stops. A later lock-aware Node compatibility release could reduce maintenance cost, but is neither required nor assumed. No production step occurs without later approval.

### D7. External effect contract: no universal exactly-once claim

The advisory lock controls healthy application-owned **initiation**, not provider delivery. Process death cannot recall an accepted external call. Every concrete effect is classified before migration/cutover:

| Class | Current families / proof required | Enforceable guarantee |
|---|---|---|
| **Transactionally fenced** | DB-only writes whose current owner-token/lease predicate is checked in the same transaction as mutation/final state | stale owner cannot commit that fenced transaction; no claim about prior external calls |
| **Durably idempotent/deduplicated** | RevenueCat event ingestion and automatic-operation receipts only where an existing durable unique key/receipt proves replay suppression; provider keys only if already present | replay converges to one durable application effect within the proven key scope |
| **Naturally idempotent** | deterministic cache replacement, upsert/replace, delete/retention where repetition has the same application state | repeats may cost resources but converge to the same state |
| **At-least-once / ambiguous** | FCM sends; provider mutations/billable computations; Auth0/RevenueCat management; recorder/process launch; timeout after request bytes; any effect lacking durable proof | outcome may be success, failure or duplicate; report unknown, never claim exactly once |
| **Read-only external call plus separately classified commit** | WSF/weather/tide/ticket/S3/Auth0-userinfo/detector-style reads/computations | provider read/cost may repeat; only a subsequent DB commit receives fencing/idempotency guarantees |

The concrete ledger records class, initiation point, current timeout/retry window, lease/dedup evidence and takeover policy for each job/provider effect; an unclassified effect blocks activation. On graceful scheduler stop/loss, atomically close scheduled-job and scheduler-originated provider-call admission, allow the existing bounded drain and mark calls already handed to transport as possibly unknown. On unclean death, a successor may own the advisory lock but keeps each operation quarantined until existing lease/fixed-slot deadlines and its effect-specific uncertainty window permit current recovery behavior. If no finite certainty bound exists, quarantine remains unresolved until manual reconciliation or recorded risk acceptance; it is not silently timed out. A successor does not immediately replay an ambiguous invocation merely because the lock is free. DB fencing rejects stale terminal writes; it cannot retract external effects.

No new outbox, idempotency table, provider protocol or exactly-once guarantee is hidden in the rewrite. Stronger guarantees require separately approved schema/protocol work. Benchmarks use inert one-shot sinks.

### D8. TypeScript compiler-based generation

The pinned TypeScript program recursively discovers every TypeScript source under `shared/**` (`.ts`, `.tsx`, `.mts`, `.cts` and declaration sources) without a configured file/symbol relevance allowlist. It resolves re-exports, aliases, defaults, namespaces and `export *`, and classifies every exported type or type-bearing value as generated data, explicit semantic mapping, Node-only callable, executable nondata or unsupported build failure. Any newly discovered unclassified source/export fails generation automatically.

Generated Rust is read-only/deterministic. No opaque `any`/JSON placeholder succeeds. Current validators define wire behavior. Preserve optional/missing/null, literals/discriminators, key policy, numbers, Unicode/escaping, dates/times/timezones/DST and malformed-input behavior. Callable React/stream interfaces may remain Node-only; Luxon-like values require semantic mappings.

`PublicSsrRenderDocumentInput.snapshot: unknown` remains an untrusted boundary, not a widening escape hatch. Its explicit mapping is `UnvalidatedJson<PublicSsrSnapshot>`: generated Rust validation/deserialization succeeds before a frame is sent, and Node runs the canonical `PublicSsrSnapshot` validator again before render. Neither side accesses or forwards opaque generic JSON after validation.

During P1, only a receipt-bound read-only-discovery manifest may be materialized for baseline mapping. After the P1 baseline/fidelity-or-limitation gate, P2 may persist the canonical operation manifest with a format version and content hash. Generated TS/Rust constants attach `operation_manifest_version` to route/job telemetry, renderer handshake and benchmark receipts. A version/hash mismatch fails startup or invalidates comparison.

### D9. Minimal dependency allowlist

Adopt the low-level async option recommended in `.omx/plans/rust-backend-dependency-evidence.md`, subject to an exact Rust 1.97.1/ARM64 locked-graph gate. This is capability-by-capability approval, not bulk permission to add every candidate. Reference versions in the evidence are observations, not pins.

| Capability | Candidate posture | Gate / rejected alternative |
|---|---|---|
| Async sockets/timers/signals | `tokio`, minimal `rt-multi-thread/net/time/signal/sync/io-util`; macros only if used | Reject blocking thread-per-wait and `full` feature. Bound CPU-heavy work off runtime workers. |
| Inbound HTTP/1 | `hyper` plus only required `hyper-util`, `http-body-util`, `bytes` glue | No Axum/Actix/Warp/Rocket/Tower middleware. Enable HTTP/2 only if deployed origin evidence requires it. |
| Outbound HTTP | one long-lived `reqwest` client, defaults off, Rustls, only proven JSON/form/query/body features | No blocking/cookies/proxy/multipart/charset/decompression unless an inventoried provider fixture requires it. |
| TLS/crypto | one `rustls` provider using non-FIPS `aws-lc-rs`; reuse AWS-LC for SHA-256/HMAC/random/constant-time operations | No custom crypto, OpenSSL/native-tls or simultaneous Ring/AWS-LC. Native C/C++/assembly and ARM64 cross-build are explicit gates. |
| Wire JSON | `serde`/`serde_json` plus generated adapters | Serde defaults are not TS semantics; generator/fixtures enforce presence, numbers, dates and keys. |
| PostgreSQL | `tokio-postgres`, `deadpool-postgres`, one Rustls connector | No ORM/query builder. Preserve pool max 15 initially. Current `require=true`/`rejectUnauthorized=false` needs an isolated reviewed no-verify adapter and TLS fixture; do not silently harden. |
| Time zones/scheduling | `jiff` with system zoneinfo features; Tokio monotonic waits | No cron crate. Typed finite schedules and DST/clock-jump tests. Bundle tzdb only if final image lacks zoneinfo. |
| JWT/JWK | `jsonwebtoken` with AWS-LC, exact current algorithms/issuer/audience/leeway/kid | Passively maintained status is a pre-cutover re-review and replacement-seam requirement. No second JWKS package. |
| URL/regex/base64/UUID | `url`; `regex` only after ECMAScript pattern inventory; `base64`; `uuid` with minimal features | Differential WHATWG/RegExp fixtures; unsupported JS lookaround/backreference stops migration rather than silent rewrite. |
| HTML | `scraper` only after real selector/malformed-HTML fixtures; `html2text` only if golden outputs prove needed | No browser-DOM equivalence claim and no broad DOM stack. |
| Google OAuth/FCM | official `google-cloud-auth` for service accounts; direct FCM HTTP through Reqwest | Built-in AWS WIF source is not assumed ECS-compatible. Preserve FCM retry/token semantics. |
| ECS credentials/WIF | official `aws-config` credential chain plus `aws-sigv4` signer if Google programmatic WIF needs it | Large graph and duplicate crypto primitives are explicit costs. Fake ECS credential and signed-token fixtures plus authorized non-prod ARM64 proof required. Never port handwritten HMAC signing. |
| Private S3 GetObject | **Decision gate:** compare (a) Reqwest plus official `aws-sigv4` signing and tightly bounded endpoint/redirect/checksum handling against (b) feature-minimal official `aws-sdk-s3` | Prefer the narrow signer adapter only if complete private-GetObject/fallback/redirect/error fixtures and non-prod ARM64 check pass. Otherwise use the SDK despite graph cost. Never implement SigV4 or silently make the object public. |
| Compression | Precompress immutable build assets; conditionally use `async-compression` with Tokio+gzip only for dynamic/negotiated parity; Brotli remains a separate conditional feature | Rust owns static and SSR transport. Inventory encoding/content-type/threshold/flush/HEAD/error/`Vary` behavior before selecting runtime codecs. No broad codec bundle. |

Default features are disabled unless justified. Every direct import is direct in the manifest even when transitive. Each entry records necessity, locked transitive graph, enabled features, license, maintenance/security, ARM64 support and removal trigger. No general framework, ORM, broad SDK by default, generic middleware, cron, image/QR/PDF codec, cookie store, Firebase SDK, generic error crate or utility grab bag.

Only after the P1 baseline/fidelity-or-limitation gate may P3 create/resolve Cargo manifests, toolchain files or an exact `Cargo.lock`; no dependency download, feature spike or Rust candidate build precedes it. This plan does not authorize committing the lock. Graph size/minimality are unknown until resolution. Inspect `cargo tree -e features`, duplicates and target/native/proc-macro classes; prove one TLS provider and no unintended OpenSSL. Define one named locked production feature set and compile-time errors for forbidden combinations (both crypto providers, both PostgreSQL connectors, SDK plus narrow S3 adapter, incompatible compression paths). Validate only that production set in ordinary fmt/clippy/test/build. Build each approved contingency separately; never use `--all-features`. Audit sources/advisories/licenses with an approved mechanism; `cargo audit`/`cargo deny` are proposed tools, not installed or completed evidence. Record build time, binary/container size, cold start and aggregate RSS/CPU for large AWS/Google/HTML exceptions.

## Alternatives

1. **Renderer sidecar:** stronger isolation but infrastructure/hop cost; measured contingency.
2. **Node ingress proxy:** rejected; Node remains hot-path and hidden legacy owner.
3. **Rust schema generating TS:** rejected; TS must remain canonical.
4. **Rewrite migrations in Rust:** rejected; risk without runtime benefit.
5. **Std-only TLS/PostgreSQL/JWT/JSON:** rejected; unsafe protocol reimplementation.

## Consequences

- Hot API/jobs are Rust, but the web task includes minimal Node plus built React SSR.
- Node singleton-coupled snapshot/cache logic must move; relocating only `entry-server.mjs` is insufficient.
- Build produces a Rust web target and separate Node migration target.
- Compatibility corpus and owner protocol are release blockers.
- Dependency minimality is an outcome of the locked production graph and capability measurements, not a pre-resolution claim.

## Acceptance checks

- Import scan/runtime probes prove renderer cannot import server composition, reach PostgreSQL/providers or start background work.
- Dynamic route/job inventories and exhaustive `shared/**` export discovery match versioned canonical manifests without unexplained items.
- Frozen Tier C/Tier F baseline evidence exists before candidate edits, or Tier F unavailability is explicitly bound to unsupported production-end-to-end claims.
- Current configured health/tunnel order and target scheduler-independent web gate are separately proven; cold Node→passive Rust→active Rust and symmetric rollback rehearsal has no unpatched Node/Rust overlap.
- Killing an owner closes controllable initiation, fences proven DB writes, records unknown external outcomes and enforces lease/quarantine takeover; tests do not claim universal duplicate prevention.
- Rust serves all API/static traffic while legacy Node web is absent.
- Migration target applies/status-checks unchanged history on fresh/current-schema test DBs.
- After storage approval, ARM64 artifact reaches readiness, renders React and drains within ECS limits.

