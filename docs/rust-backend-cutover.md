# Rust backend cold cutover and recovery

This runbook defines the future operator sequence for replacing the legacy Node
API and job runtime with the Rust API and job runtime. It is a **cold, serial
handoff**, not a rolling deployment. It does not authorize a production change.
A production attempt requires a new approval, a named maintenance owner, and a
release packet proving every blocking gate below.

The pure Node React renderer supervised by Rust is part of the Rust release. In
this document, “Node runtime” means the legacy Node API, provider, and scheduler
runtime, not that renderer and not the [separate one-shot Sequelize migration
artifact](../migration-runtime/README.md).

## Non-negotiable invariants

1. The legacy Node runtime and the Rust runtime never run at the same time.
   Unpatched Node does not honor the Rust advisory lock or effect quarantine.
2. Web readiness and scheduler ownership are independent. Rust first reaches
   `WEB_READY_SCHEDULER_PASSIVE`; it can serve requests there, but it cannot
   register or start startup, fallback, direct, or scheduled work.
3. Scheduler activation requires both the dedicated-session PostgreSQL owner
   lock and completed effect-specific quarantine. Lock availability proves only
   that no current session holds that lock. It does not prove that an external
   call failed, completed, or will not complete later.
4. A lost owner immediately closes new job and provider admission. Recovery
   never infers safety from elapsed time and never auto-reacquires ownership.
5. Historical Sequelize migrations run only from the separate one-shot Node
   migration artifact. The Rust web artifact does not ship Sequelize. Recovery
   never automatically reverses migrations.
6. Database fencing, durable or natural idempotency, and ambiguous external
   outcomes remain distinct. An outcome that cannot be proven stays `unknown`
   until manual reconciliation or a separately recorded risk acceptance.

The lifecycle implementation and its admission rules are defined in
[`rust/src/jobs/ownership.rs`](../rust/src/jobs/ownership.rs) and
[`rust/src/jobs/scheduler_owner_control.rs`](../rust/src/jobs/scheduler_owner_control.rs).
The reviewed effect inventory explains the limits of the owner lock in
[`backend-inventory/persistence-effects.md`](backend-inventory/persistence-effects.md).

## Blocking release gates

The cutover owner must mark every row `passed` in the signed release packet.
`pending` means no production cutover.

| Gate                     | Required evidence                                                                                                                                                                                        | Repository status at authorship                                                                                                                                                                                                                                                                                                                                                                          |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| API and policy closure   | All dynamic routes, auth classes, mutations, static/discovery responses, error envelopes, cache rules, and rate policies have differential parity receipts; no API request can reach the legacy runtime. | Pending release receipt.                                                                                                                                                                                                                                                                                                                                                                                 |
| Providers and jobs       | Every provider and scheduled operation passes output, state, retry, failure, notification, cadence, and timezone parity. Every effect has an accepted takeover rule and runtime evidence.                | Static inventory has zero unclassified sites, but its [runtime-validation list](backend-inventory/persistence-effects.md#runtime-validation-still-required) remains blocking.                                                                                                                                                                                                                            |
| Renderer boundary        | Immutable Rust and renderer image digests, renderer build and operation-manifest versions, process-tree shutdown evidence, and fallback/browser receipts.                                                | Pending release receipt.                                                                                                                                                                                                                                                                                                                                                                                 |
| Schema compatibility     | Exact ordered migration identity, schema fingerprint/relation policy, and compatibility with both candidate and rollback image.                                                                          | The inventory records 57 migrations and migration-order hash `7d572c428642343ee54e778e4f8107acce846ed06153a61bf65887afce28d9c9`; the disposable PostgreSQL 16 run matched the historical fingerprint. Target-image and rollback-image compatibility still need a release receipt.                                                                                                                        |
| Lifecycle rehearsal      | The complete cutover, graceful loss, unclean loss, takeover, and symmetric rollback pass on a marked disposable stack without production credentials or routes.                                          | The current-build no-egress rehearsal passed serial cutover and rollback. The cloud deployment still requires its own immutable release receipt.                                                                                                                                                                                                                                            |
| Health and tunnel order  | The target task definition gates `cloudflared` on scheduler-independent `/readyz`, preserves `/healthz` as liveness, and proves that the tunnel cannot admit traffic first.                              | **Pending candidate artifact and deployment rehearsal.** The default web health check still uses `/healthz`. The candidate-only Terraform switch selects the native `/readyz` command while preserving the `cloudflared` `HEALTHY` dependency. See [`infra/aws/terraform/main.tf`](../infra/aws/terraform/main.tf) and its [topology notes](../infra/aws/terraform/README.md#cloudflare-tunnel-cutover). |
| Performance and capacity | Frozen Node baseline and candidate receipts compare aggregate Rust, retained renderer, database/provider work, cold start, CPU, RSS, cores, and route/job p50/p95/p99 on equivalent inputs.              | Pending accepted receipt.                                                                                                                                                                                                                                                                                                                                                                                |
| Recovery readiness       | Immutable rollback image, separately tested migration artifact, migration compatibility decision, named roles, observability window, and approved abort thresholds.                                      | Pending release packet.                                                                                                                                                                                                                                                                                                                                                                                  |

Repository-local tests and smoke logs are inputs to these gates, not production
observations and not substitutes for an immutable release receipt.
The historical six-minute frozen Node observation remains evidence for that
run, but its temporary replay capsule and exact rollback build are no longer
available. The [current-build serial rehearsal](#local-rehearsal-evidence)
proves local process order, not exact frozen-baseline parity or cloud delivery.
The [local runtime verification guide](../rust/runtime/README.md) gives the
commands and results for paired API and fixed-page SSR timings, the native
renderer package, and physical SQL and provider fixtures. The local scheduler
probe checks one leased tide refresh and fences its duplicate, lost-owner,
and stale-token cases. These tests do not register the production schedule
roster or admit production traffic.

The opt-in image has a passive deployment command with hostname-verified RDS
TLS, loopback-only sidecar forwarding, signed Auth0 routes, accounted Places
and Routes, and ECS-backed OTA. The isolated retest boots that command with
synthetic settings and a disposable TLS PostgreSQL server before measuring
the optimized binary. The independent covered scheduler command is outside
the default task definition; its exact roster is in
[`COVERED_JOBS`](../rust/runtime/src/live_scheduler.rs). It is for scoped
rehearsal after the prior owner is stopped and outstanding effects are
reconciled. Provider fixtures do not qualify the production identity chain,
the ARM64 artifact or the full schedule takeover and rollback. The S3 and
Google identity-token requests share scoped [official SigV4 signing](https://docs.rs/aws-sigv4/latest/aws_sigv4/http_request/index.html);
the signed request fixtures are not authorization to use a real task role.
Wave2Go is configured without network access at boot; only an admitted
ticket read can open its fixed HTTPS transport. Neither a green isolated
retest nor a green native verification workflow authorizes
traffic cutover.

The reviewed Terraform options still default to the Node singleton. For
an approved maintenance window, `web_desired_count = 0` supports the stop
boundary. Native readiness is selected independently from
`rust_scheduler_quarantine_acknowledged`; the latter requires the verified
previous-owner stop and effect reconciliation below, native readiness, and
an existing on-call SNS topic in `rust_scheduler_alarm_topic_arn`. The
one-minute scheduler-fault alarm is independent of web probes. Measure log
ingestion, alarm evaluation, and actual page delivery during the release
rehearsal rather than treating its configured period as a delivery bound.

### Local rehearsal evidence

The November 30 current-build rehearsal completed in 60.479 seconds in a
private no-egress namespace, on one disposable database with synthetic
identities. After the Node process reached readiness and stopped, Rust ran
passive, then held one advisory lock and admitted a real scheduled operation
after the 30-second quarantine. The denied fixture WSF call failed without
retiring scheduler ownership. Rust returned through passive and stopped;
the identical current Node build then reached readiness alone. The separate
physical owner probe verified contention, session loss, explicit takeover,
and drain.

Reproduce with
`python3.14 -I -B rust/runtime/cold_cutover_smoke.py /path/to/optimized/ferry-server`.
The checked run used Rust SHA-256
`1601df4dd3890d732233f0a7e267acc6baf1be3dc23e273c82479a5f4092f663`
and current Node release SHA-256
`9cbc1909c35ba9813c40fd7555c0cbcb5535e5c42a8c3fb7dc665b24ab6ffe1b`.
The 60.479 seconds is the test's total elapsed time, not production cutover
downtime. This does not qualify the ECS rollout, ARM64, Cloudflare, external
providers, or a repeat of the frozen Tier F comparison.

## Required release packet

Store the following as one immutable, timestamped packet. Record identifiers and
hashes, not credentials, tokens, request bodies, user identifiers, or exact
locations.

- change approval, maintenance window, incident commander, deployment
  operator, database owner, effect-reconciliation owner, and observability and
  privacy owner;
- source revision plus immutable Rust, renderer, migration, and rollback image
  digests;
- operation-manifest, renderer-build, generated-contract, migration-order, and
  schema fingerprints;
- old and candidate task-definition revisions, desired and running counts,
  essential-container settings, stop timeout, and the exact health/tunnel
  dependency graph;
- process census proving which legacy server, scheduler, Rust server, renderer,
  and tunnel processes exist at every boundary;
- database session census, advisory-lock key, owning backend identity, owner
  epoch, lease/token/heartbeat states, and schema receipt;
- per-effect-family last initiation, accepted takeover rule, drain/lease bound,
  reconciliation result, and any unresolved `unknown` outcome;
- `/healthz`, `/readyz`, tunnel, scheduler-state, and public semantic-smoke
  observations tied to the same task revision and image digest; and
- timestamps for public-web downtime, scheduler gap, missed or skipped
  invocations, source freshness, route-class latency/errors, and notification
  outcomes.

The existing reliability runbook defines privacy-safe telemetry and immutable
deployment evidence in [`reliability-operations.md`](reliability-operations.md).

## Cold cutover: Node to Rust

Each numbered boundary requires an evidence entry and an explicit `continue` by
the incident commander. Do not skip forward to reduce downtime.

1. **Freeze identities and admission.** Verify the release packet, declare the
   maintenance window, capture the current task/image/schema/process/session and
   effect state, then remove public admission using the approved maintenance
   control. The production-default tunnel does not use `/readyz` to withdraw
   traffic, so a 503 readiness response alone is not an admission control.
2. **Drain Node to zero.** Close new Node HTTP and scheduler admission, wait only
   for the documented bounded drain, stop the legacy Node task, and prove its
   desired and running counts are zero. The process and database-session census
   must show no legacy Node API, startup callback, fallback timer, scheduled
   callback, or provider initiator. Do not launch Rust while any remain.
3. **Start Rust passive.** Launch the exact approved Rust release with active
   scheduling disabled. Require liveness, database and renderer readiness, then
   `WEB_READY_SCHEDULER_PASSIVE` and `/readyz` from the same task revision. Prove
   that there are no scheduler registrations, owner session, provider starts,
   or effect initiations. Only after the target tunnel dependency has observed
   this `/readyz` may public web admission open.
4. **Reconcile the old generation.** For every effect family, inspect the final
   Node initiation, lease/token/heartbeat and durable result. Wait for the
   family’s proved finite bound where one exists. Reconcile every ambiguous
   external call separately. Advisory-lock availability and an expired lease do
   not resolve an external `unknown` outcome.
5. **Request active ownership.** Set the separately audited active-desired
   control. Require one dedicated PostgreSQL owner session, a strictly newer
   owner epoch, and completed quarantine for every effect family before the
   state becomes `SCHEDULER_ACTIVE`. Reobserve that exact session before the
   first registration, deadline, dispatch, or external effect.
6. **Prove single initiation.** Capture the scheduler roster, first due
   boundaries, leases, and provider initiations. Exactly one healthy owner may
   initiate new work. Do not replay a boundary merely because it occurred
   during the maintenance gap; use that operation’s documented missed-run or
   reconciliation policy.
7. **Observe and close the window.** Run the approved anonymous semantic smoke
   and observe the complete acceptance window. Record web downtime, scheduler
   gap, skipped/missed work, freshness, notifications, route-class latency and
   errors. Close maintenance only after every accepted threshold passes.

## Symmetric rollback: Rust to Node

Rollback remains cold and serial even during an incident. Starting Node early
can create a second initiator and can replay an outcome Rust still considers
unknown.

1. **Close public and scheduler admission.** Apply the approved maintenance
   control. Move the healthy Rust owner from `SCHEDULER_ACTIVE` to
   `WEB_READY_SCHEDULER_PASSIVE`, closing generation admission before discarding
   deadlines or releasing the owner session. If ownership was lost, preserve
   `SCHEDULER_LOST`; do not pretend it was a planned stop.
2. **Drain the Rust generation.** Record the final admitted epoch and wait only
   for the release-packet drain bounds. Classify calls already handed to an
   external transport as completed, failed, or `unknown`. Release the physical
   owner session only after admission is closed. Lock release is not effect
   completion evidence.
3. **Stop Rust to zero.** Stop the Rust task and prove zero desired/running Rust
   tasks, no supervised renderer descendant, no owner session, and no surviving
   Rust job/provider process. Do not start Node while any remain.
4. **Reconcile before Node.** Apply the same per-effect lease, fencing,
   idempotency, and unknown-outcome rules used during cutover. Unpatched Node
   cannot enforce Rust quarantine. An unresolved unknown blocks Node startup
   unless the incident commander and effect owner record a separate, explicit
   risk acceptance covering the possible duplicate or omitted effect.
5. **Start Node alone.** Reconfirm that the deployed schema is compatible with
   the immutable rollback image. Do not reverse migrations automatically.
   Launch only the approved Node task and prove it is the sole API and scheduler
   initiator before allowing the tunnel to admit traffic.
6. **Observe recovery.** Run the rollback semantic smoke and the accepted
   observation window. Record the same downtime, scheduler-gap, freshness,
   notification, latency, and error evidence as cutover. Preserve the failed
   Rust release and evidence for diagnosis; do not mutate receipts to make the
   rollback appear clean.

## Owner-loss recovery while Rust remains live

When the exact owner session is lost, Rust must enter `SCHEDULER_LOST`, reject
new job/provider admission, close the old generation, and continue web service
only if ordinary web readiness remains healthy. A separate degraded scheduler
signal must identify the lost epoch without exposing database details.

The operator chooses one of two serial paths:

- **Rust takeover:** keep the lost process non-admitting, resolve or explicitly
  retain every old-generation unknown outcome, retire the old task, acquire a
  new exact session with a newer epoch in the successor, complete quarantine,
  and only then activate; or
- **Node rollback:** follow every step in [Symmetric rollback](#symmetric-rollback-rust-to-node),
  including Rust-to-zero and manual reconciliation before Node starts.

No restart loop, desired-count reconciliation, lock availability, or healthy
web probe grants scheduler ownership.

## Abort and hold thresholds

An `abort` closes public and scheduler admission and begins the applicable
serial recovery sequence. A `hold` keeps the current non-admitting state and
forbids progression. It never means “continue after a delay.”

| Signal                                   | Threshold and action                                                                                                                                                                                                                             |
| ---------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Authentication or authorization          | Any unauthorized success, privilege-boundary mismatch, or expected authenticated flow failure: **abort immediately**.                                                                                                                            |
| Privacy and caching                      | Any credential/identifier/body in telemetry, any private response cached, or any secret exposed to the renderer: **abort immediately** and invoke the privacy owner.                                                                             |
| Data and schema                          | Any unreviewed mutation, schema/fingerprint mismatch, constraint violation, stale fencing token changing successor state, or migration incompatibility: **abort**; do not reverse migrations automatically.                                      |
| Notifications and other external effects | Any unintended notification/effect or unexplained duplicate: **abort**. Any unresolved external outcome: **hold activation/Node restart** pending reconciliation or separately approved risk acceptance.                                         |
| Initiator count                          | Anything other than exactly one active initiator after activation, or anything other than zero at a zero boundary: **abort immediately**.                                                                                                        |
| State/lock custody                       | Wrong state transition, reused/non-increasing epoch, lock/session mismatch, or work admitted in passive/lost/draining state: **abort immediately**.                                                                                              |
| Health/tunnel order                      | Tunnel admission before candidate `/readyz`, `/readyz` depending on scheduler ownership, or `/healthz` used as the target tunnel-admission proof: **abort**.                                                                                     |
| Semantic smoke                           | Any required path, status, envelope, auth, cache, or SSR mismatch: **abort**.                                                                                                                                                                    |
| Scheduler gap and missed invocations     | The accepted per-operation maximum and missed-run policy are **not yet approved**. Missing values in the release packet: **hold before production**. Any observed value above the accepted packet threshold: **abort or remain passive**.        |
| Source freshness                         | Accepted maximum age/unavailable duration by source is **not yet approved**. Missing values: **hold before production**. A breach during the window: **abort**.                                                                                  |
| Latency and error rates                  | Route/job thresholds require the accepted P10 baseline; the objectives in the reliability runbook are proposed, not attained. Missing accepted p50/p95/p99, failure, timeout, and error limits: **hold before production**. A breach: **abort**. |
| Evidence continuity                      | Missing timestamps, digest/revision mismatch, incomplete process/session census, or a receipt that cannot be tied to the running artifact: **hold**.                                                                                             |

## Operator handoffs

Every handoff is written into the release packet with UTC time, current state,
owner epoch if any, open unknown outcomes, current admission state, and the next
authorized action.

- The **incident commander** alone records `continue`, `hold`, `abort`, window
  close, and any request for a separately approved risk acceptance.
- The **deployment operator** owns task counts, immutable image/task identities,
  process census, health/tunnel order, and admission changes.
- The **database owner** owns schema compatibility, migration identity, session
  census, lock custody, leases, fencing tokens, and the decision that rollback
  needs no database reversal.
- The **effect-reconciliation owner** signs each family’s quarantine result and
  keeps ambiguous external calls `unknown`; this role cannot infer completion
  from lock release.
- The **observability and privacy owner** validates redaction, semantic smoke,
  freshness, notifications, latency/errors, and evidence completeness.

If a role cannot complete its evidence, the system remains at the safest
already-proved non-admitting boundary. Production approval cannot be inferred
from repository tests, elapsed time, a healthy liveness probe, or the existence
of this runbook.


## Routine Rust-to-Rust web releases

The production workflow is restricted to an already active, stable ARM64 Rust
singleton, with serial 100/0 service configuration and rollback disabled. It
qualifies both native architectures, builds separate web and migration images,
and records immutable image and task identities before mutation. Schema or
detector changes since the serving release require a separate compatibility
decision; they are not admitted by the routine workflow. A recorded decision
lives in `docs/compatibility-reviews/` with a matching
`scripts/rust-compatibility-receipt.json`. The receipt admits only its exact
serving release and the exact `server/migrations`, `migration-runtime` and
`detector-runtime` trees, so it stops matching once that release is replaced.

The unchanged migration set must complete successfully in the database-only
migration task. The old scheduler must exit cleanly and the service must have
zero desired, pending and running tasks before the new revision is admitted.
The native scheduler starts passive, acquires ownership and applies quarantine
before activation. The deployment requires a task-specific active log receipt,
no observed scheduler fault, the expected serving SHA, and anonymous semantic
smoke before publishing OTA. Readiness alone is not scheduler evidence. The workflow polls the exact rollout
and container status after ECS's stability waiter because those observations
can lag. A retry with the same serving release and image digest repeats the
migration check and verification without stopping the current owner.

An ambiguous shutdown, failed migration, ownership failure or mismatched
receipt halts the workflow. Do not force a Node rollback or automatically
restart the old owner; reconcile unknown outcomes and use the captured recovery
identity with the incident protocol above.
