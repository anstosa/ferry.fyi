# Ticket email notice provenance compatibility review

Status: independent technical compatibility review approved on December 31, 2026.
The approval covers the exact serving release and three candidate trees below.
No production migration, deployment, or publication is established by this review.
Publication remains gated on the final runtime and release checks. This document
records technical compatibility rather than a separate owner sign-off.

## Exact release boundary

The observed serving release is `c4ffeee9db8f1e897298fa53ea02f9581ee251d7`.
Admission applies only while that release serves. The candidate adds only
`20261231000100-add-ticket-email-notice-provenance.js`; the migration and detector
runtimes remain unchanged. Bind the eventual receipt to these exact tree IDs:

| Tree | Candidate tree ID |
| --- | --- |
| `server/migrations` | `6314523637af8ead1ef14e3002f0eb69f9551e3a` |
| `migration-runtime` | `66ce1e329bb785d9cc9fd5682e5fff06bd4abe2d` |
| `detector-runtime` | `29e37ebfc075347a892ed70ec772fc80b0e9b432` |

## Schema and compatibility

The transaction adds nullable `ticket_email_inbox.notice_pending_sources bigint[]`
without a default, a bounded CHECK for 1–50 source references on complete forwards,
and one erasure trigger/function. It does not copy ticket codes, change the
pending-code primary key, create another outbox, or change existing mail ownership.
The erasure trigger clears the array when the existing canonical erasure function
sets `import_state=erased`, including calls from a predecessor runtime.

Each new complete forward records which existing pending source rows hold its
codes while the mailbox is locked. A verification notice requires surviving
pending work in that exact mailbox generation. Claiming deletes those source rows;
no reference can authorize a notice after its associated claim. Enqueueing clears
the array and raw MIME atomically. Erasure and the existing 30-day retention
boundary clear the metadata. Predecessor complete rows have no reconstructible
cross-receipt provenance, so they use only surviving exact-source pending evidence.
Older partial and unsupported forwards are recovered in bounded batches.

The predecessor uses named-column inserts and updates, which remain compatible
with the nullable field. Its claims delete entire source groups, preserving the
new reader's surviving-pending check after a rollback. It does not populate new
cross-receipt intent. An older sender requires raw MIME and cannot send a receipt
attachment from the new rawless notice rows. Pause outbound mail before an
application rollback while notices remain unresolved: the predecessor cannot
service those notices and would repeatedly reserve them. Preserve the advanced
schema and accepted work for a forward fix. The down migration refuses to remove
retained provenance and is not part of routine production recovery.

## Qualification evidence and limits

The supported schema fixture applied the exact historical 61 migrations, the four
unchanged notification migrations, and this additive migration on disposable
PostgreSQL 16.15. A seeded 65→66 qualification on PostgreSQL 17.10, matching the
production major, passed too. Both stages retained all 247 public relations.
The candidate catalog SHA-256 is
`e140b726cb8407aa49cc7c488c1f05fd74ccb2df0832edae11d828a3aeb90878`;
the migration SHA-256 is
`bf1536525ffa9ec3dd8f46e7c6c08af16cf95dd64f2a2d5d71d63e2cf6db2e98`.
The new receipt also binds the erasure function semantics, which are outside the
older catalog fingerprint. Historical schema receipts remain byte-identical.

Seeded checks preserved an incumbent retained receipt, exercised predecessor
named-column insertion and settlement against the advanced schema, recorded
candidate provenance, and cleared it through the predecessor erasure function.
A preserved local binary built from the serving source, SHA-256
`cfece15b97b227fcec7deba8d33231e023670c9838785c7204b7aa2c8231cefe`,
passed its mail custody self-check on the fully upgraded PostgreSQL 17.10 schema.
This covers local same-source behavior, not the deployed ARM64 image. The
measured 320 ms migration CLI wall time belongs to a small disposable seeded
fixture and is not a production lock-time or outage estimate. Integrated candidate
runtime checks and the final configured review are required before publication.

## Cutover and recovery

Keep the existing serial drain-before-migration deployment and all immutable
release, image, scheduler-owner, database and public-contract checks. The nullable
change takes a table lock and validates the new CHECK, so the usual public outage
includes drain, migration and replacement. No migration/runtime/deployment gate is
relaxed. A failed or ambiguous cutover holds activation until the actual task,
ledger and custody state are reconciled; no blind migration or send retry.
Recheck the serving SHA and all three tree IDs immediately before launch. The
production workflow must qualify the exact commit on both native architectures,
apply migrations once, verify serving release/public contracts, then publish OTA.
Cloudflare Worker publication is a separate code-only operation that must preserve
bindings, routing, compatibility, observability and disabled public previews.
