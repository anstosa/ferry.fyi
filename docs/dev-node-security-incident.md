# Development Node incident — 2026-12-24 UTC

## Current status — explicit user-directed restoration

The user declined credential rotation and explicitly requested dev be restored.
Fresh patched, immutable Node services are running; no compromised container was
restarted. The dev site and email ingress have been restored on the original
origin. Credentials were reused unchanged as requested. This is not a claim of
credential safety or complete host clearance.

The original client and API evidence containers were renamed and remain stopped
with restart disabled; the old shared dependency volume remains unused. The
active startup marker was archived as
`~/.config/ferry-fyi/dev-node-incident-restored-20261224.json`, retaining the
no-rotation decision and unresolved host-review status. Metadata-version checks
and legacy-volume/evidence-container protection remain in the launchers.

The original native custody container was gracefully drained and restarted with
the verified image-pipeline binary. The single additive image-storage migration
was applied only to the marked local development database. The confined PDF
containers were replaced with the tested renderer image; their stopped
predecessors were retained. No production rollout, DNS/provider changes,
credential revocation or rotation was performed.

## Original containment boundaries

The development client, compatibility app and API containers are quarantined.
All four consumers of `ferryfyi_app-node-modules` are stopped with automatic
restart disabled. The contaminated containers, image and volume are retained
for evidence, not repaired in place. Do not start them or reuse that volume.
Native ticket-mail custody and PostgreSQL were left running. Public inbound
email is unavailable because its trusted ingress proxy is offline; continued
local custody does not mean new mail is being accepted. No PDF image
migration or native feature rollout was performed as part of containment.

A private `~/.config/ferry-fyi/dev-node-quarantine.json` sentinel blocks the
repository's development launchers before they load `.envrc`. Its presence is a
safety interlock, not authorization to rotate credentials or deploy. Do not
remove it merely because a build passes.

## Observed evidence

The final web rebuild failed while parsing injected Vite code. Read-only copies
show `_LILITH_VITE_V3` injection and `.node_init.cjs` / `.v33.cjs` preload code,
including remote execution, file collection and cron persistence. Persistence
files also existed in the client, compatibility app and API writable layers.
This is confirmed compromise, not just an advisory finding. Exfiltration and
initial entry have not been established.

Evidence and sanitized container metadata are outside Git at
`~/.local/share/ferry-fyi/security-incident-20261224` (restricted directory).
Working build logs also remain in `/tmp/ferry-security-incident`. Container Vite copy:
`container-00`, SHA-256
`2e304b9ed81fad319c2e57150cff20f185b41444a4c18f3661c27ffdf04b101c`.
Do not execute evidence files. Retain the restricted evidence copies; they contain attacker code and
operational metadata.

The installed Vite 8.3.5 with Rolldown 1.2.15 was vulnerable in the network-exposed
configuration according to [GHSA-p4f5-76q4-ffq7](https://github.com/vitejs/vite/security/advisories/GHSA-p4f5-76q4-ffq7).
This is a plausible entry path, not proof of the initial vector. The recovery
uses the minimum Vite 8.3.7 patch and its patched Rolldown dependency; an old
clean copy of vulnerable software is not a safe public development server.

## Exposure assessment

The compromised containers ran as root, shared writable dependencies and had a
writable repository mount. `.envrc`, private server environment values and
repository contents were accessible. Treat available credentials as potentially
exposed, including Auth0 management, Firebase service account, Google APIs,
RevenueCat API/webhook, supporter signing, WSDOT and Sentry credentials where
present. No credential values are recorded here or in the evidence report.
Do not infer a credential is safe merely because no exfiltration log was found.

A bounded read-only audit found no matching indicators in visible host startup
files, targeted host dependencies or repository source. Ten targeted host
package files matched official integrity-verified tarballs. This is not a
host-wide clearance: the agent sandbox could not inspect host-wide processes,
root persistence, or the user's effective crontab. A trusted host-level review
or rebuild remains necessary if that boundary cannot be established.

## Recovery rules

- Pull a digest-pinned official Node image; do not reuse contaminated images,
  package volumes, caches, startup files or container writable layers.
- Build dependencies from the reviewed manifest and lock in an isolated context,
  without credentials, repository mounts or lifecycle scripts. Validate the
  security patch and review the lock diff before adopting it.
- Copy only intended source into a fresh build, excluding environment files,
  credentials, local state, attachments, caches and old artifacts.
- Run rebuilt development services non-root, with read-only source/dependencies,
  dropped capabilities, no-new-privileges and explicitly bounded writable temp.
  Never mount the complete checkout or a shared writable module tree again.
- Prefer built artifacts rather than a public source-transforming dev server.
  Loopback binding alone is not protection when a tunnel publishes the port.
- Re-run meaningful type, lint, unit and artifact-build checks in the clean
  environment. A clean build does not validate old credentials or prove the
  host and application data were untouched.

## Initial restore gate and subsequent owner decision

The initial containment recommendation was to retain the outage until credential
rotation and host review. The user explicitly waived those prerequisites for dev
restoration and requested no rotation. The clean-image and no-contaminated-reuse
requirements were retained. Credential exposure, possible data access/tampering
and host-wide review remain unresolved; they were not converted into passing
checks. This decision does not authorize production changes.

## Offline validation completed

A separate validation image was built from a freshly pulled official Node
24.24.0 image, reviewed source and fresh registry downloads with install scripts
disabled. It has no checkout or credential mounts. Vite is pinned to 8.3.7;
the regenerated lock selects patched Rolldown 1.2.19. The lock diff is confined
to that security update and its required transitive dependency graph.

The patched Vite entrypoint matches the official tarball after SHA-512 integrity
verification. A read-only scan of 80,007 installed package files found no known
implant markers. This is not a general malware or supply-chain attestation.

Fresh clean-container checks passed:

- client and server TypeScript checks and targeted ESLint
- 13 Python supervisor tests, 1 Node startup-gate fixture and 34 targeted Vitest tests
- browser, SSR and Node server builds with artifact smoke checks
- actual Vite HTTP startup under non-root/read-only/no-new-privileges restrictions,
  with no network, no published ports, no `.envrc` and writable `/tmp` only
- private ticket-document frame headers on normal and encoded paths
- the actual host Compose wrapper refuses the active quarantine marker

All fixtures used synthetic configuration, with no live provider or user
mutations. Header tests use an inert database object instead of authenticating
a real database. Build/import prerequisites are built first within the same
isolated container. The ordinary Node warnings about future config-loader
behavior and the existing JSX transform were not suppressed or interpreted as
security failures.

These initial validation results qualify offline source/build behavior; the
subsequent user-authorized restoration is recorded at the top of this document.
At that initial validation stage, native/schema custody had not been changed.
The later dev rollout used a fresh native build (135 linked tests passed) and the
combined disposable PostgreSQL/HTTPS/confined-renderer smoke, including claims
while rendering is held and cancellation without publication on physical owner
loss. Encrypted PDFs remain unsupported and fail closed. ARM64/Fargate and
production migration compatibility are not qualified by this local restoration.

## Live dev verification after restoration

Fresh Chromium checks at `https://dev.ferry.fyi` passed for the rendered home
page, terminal/feature requests, desktop/mobile guest sign-in redirect, and a
synthetic erasure link without redemption. Ordinary browser same-origin empty
POSTs returned 401 for the new render endpoint, 410 for the retired parser and
401 for mail ingress; no message or file was accepted by these probes. Generic
Python requests encountered the edge's browser-integrity filter, not an app
failure; browser verification used ordinary navigation without bypassing it.

The hardened compatibility image includes rebuilt browser/SSR/server artifacts
before startup (the legacy router eagerly reads its HTML template). The dev
Docker target now builds the same artifact set, with a local public BASE_URL
build default; runtime Vite still uses the explicit runtime public configuration.
The generic no-credential build with that default also passed offline.

## Checkout package synchronization — 2026-12-24

The checkout's installed packages were also synchronized to the patched lock:
Vite 8.3.7 and Rolldown 1.2.19. Installation ran through the verified clean Node
image with lifecycle scripts disabled, frozen lockfile and no source/env mounts.
The successful retry used only the clean image's verified package cache with
network disabled; an initial bounded temporary-cache attempt ran out of space
before linking and did not affect the running services. Console attachments
were protected read-only during installation and retained.

The installed Vite entrypoint equals the verified running image's entrypoint.
A read-only, network-isolated import and esbuild smoke passed against the actual
checkout packages. Fresh Chromium again verified home rendering, public reads,
desktop/mobile guest sign-in and 401/410/401 PDF/mail guard responses. All seven
expected service containers are running, with healthy database/detector probes
and no restarts on the restored application containers. No credentials changed.
