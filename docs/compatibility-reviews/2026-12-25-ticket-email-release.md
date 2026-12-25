# Compatibility review: ticket email release

- Serving release: `d28cd84399c7442a7123e82dedbc647e4da50953`
- Admitted change set: `server/migrations` tree `0d7416133d04c935891779ec619c8c64dca22b09`, `migration-runtime` tree `6547dc0f6b40fff48c74d40d8ffc05129f39d4ea`, `detector-runtime` tree `29e37ebfc075347a892ed70ec772fc80b0e9b432`
- Receipt: `scripts/rust-compatibility-receipt.json`
- Decision: admitted by the repository owner on 2026-12-25, accepting the window and rollback limits below.

The routine Rust workflow refuses schema or detector changes since the serving release. This review admits exactly the change set above, and only while `d28cd843` is the serving release. Any other schema or detector change still needs its own review and receipt.

## Changes

| File                                                                   | Change                                                                                                                         | Commit     |
| ---------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ | ---------- |
| `server/migrations/20261220000100-create-ticket-wallet-commands.js`    | Adds wallet command tables, `ferry_mutate_ticket_wallet`, and the `ferry_ticket_wallet_guard` trigger on `UserSettings`        | `9c44d429` |
| `server/migrations/20261220000200-create-ticket-email.js`              | Adds ticket email tables, indexes and erasure functions, and the `ticket_email_account_erase` trigger on `UserSettings` delete | `9c44d429` |
| `server/migrations/20261220000300-order-ticket-email-erasure-locks.js` | Replaces one erasure function to fix lock order                                                                                | `9c44d429` |
| `server/migrations/20261223000100-create-ticket-pdf-images.js`         | Adds PDF image tables and indexes, and alters only the new `ticket_email_inbox` table                                          | `9c44d429` |
| `detector-runtime/**`                                                  | Camera preprocessing changes                                                                                                   | `ad504cc2` |

`migration-runtime` is unchanged. Every `DROP` in these migrations is in a `down` step. No `up` step drops or rewrites an existing table, column or row.

The detector runtime is not deployed to production. No Terraform, Dockerfile or deploy workflow references it, so its change has no production effect.

## Old code against the new schema

The serving release never sets `ferry.ticket_wallet_write`. For every `appMetadata` update without that setting, `ferry_ticket_wallet_guard` restores the stored `tickets` list. Old code's ticket saves and deletes succeed but are silently discarded. Its other settings writes are unaffected.

- **Deploy window.** The migration task runs while the old task still serves. Ticket saves and deletes between the migration and the new task becoming active are discarded. That is a few minutes; users can save the ticket again afterwards.
- **No rollback to `d28cd843`.** After the migrations apply, a rollback to the serving release silently discards every ticket save. Recover by forward-fix only.
- **Account deletion** works on both releases. The delete trigger only erases rows in the new ticket email tables.

## Verification

- `yarn test` passes on fresh PostgreSQL 16 with all 61 migrations.
- The schema smoke passes against `tests/fixtures/backend-effects/observed-schema.json`.
- The native retest passes on x86_64 and aarch64 for `57fc80d3`.
