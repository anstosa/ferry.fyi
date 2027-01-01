# Shared contract inventory

This P2 inventory is a filesystem-first, TypeScript-compiler view of every TypeScript source and raw JSON file under `shared/**`. It never executes or imports a shared runtime module. The canonical machine artifact is [`shared-contract-inventory.json`](./shared-contract-inventory.json), whose content hash is `8816ae64f8a190a964ef8594c4405250089e009446ec60beaa3cf1170feb72ab`.

## Coverage

- TypeScript sources: **72**
- effective export bindings: **647**
- canonical declarations: **641**
- value bindings: **284** (182 callable, 102 non-callable)
- raw JSON/config files: **10**
- TypeScript compiler: **6.0.3**, using `server/tsconfig.json` with all discovered shared source paths as roots

The inventory includes zero-export files, named/default/alias/star/namespace re-exports, merged declarations, construct/call signatures, and reachable private/shared declarations. IDs and declaration tuples are repository-relative; no TypeScript internal symbol IDs or absolute paths are persisted. Shared symlinks are rejected and never followed.

## Review classes

| classification | bindings |
| --- | ---: |
| `executable-nondata` | 180 |
| `explicit-semantic-library-mapping` | 6 |
| `generated-data` | 456 |
| `node-only-callable` | 5 |

- `generated-data`: an ordinary type/data declaration owned by P4 generation. The six reviewed computed canonical exports remain generated data through exact extraction/parity mappings; `executableInitializer` is a discovery fact, not a discard disposition.
- `explicit-semantic-library-mapping`: a non-callable type/data surface whose exact field or library construct requires the recorded source-backed P4 mapping.
- `node-only-callable`: only reviewed pure SSR renderer/React/stream bindings retained in the Node renderer, including document assembly and snapshot serialization.
- `executable-nondata`: shared callable behavior with nonexclusive `browser-client`, `node-renderer`, and/or `rust-manual-port` scopes from actual imports and the approved target architecture; it is not silently retained as a Node backend fallback.
- `unsupported-build-failure`: an intentional hard stop with remediation. Any row in this class fails `--check`.

Discovery and review are separate. Source files have their own review set, so a zero-export or private-only source cannot pass by adding no binding. Callable retained scopes are reviewed after discovery and may be dual-scope: browser imports retain client behavior, server imports carry planned Rust parity, and only the audited pure renderer path stays in Node. Every mapping, implementation, scope, and test evidence identity must match its registry and resolve to an existing source/test symbol. `--update` merges existing reviews by stable ID, adds new bindings/files with null review, removes stale discovered rows, writes the result, and still fails until every new row is reviewed. `--check` fails for missing, extra, duplicate, renamed, unclassified, invalid, or unsupported rows and for byte/hash drift.

## Semantic mapping contracts for P4

P2 records source-backed mapping contracts; it does not generate Rust declarations or claim P4's serializers exist.

- Each renderer snapshot occurrence maps exactly to `UnvalidatedJson<PublicSsrSnapshot>`, never generic opaque JSON. P4 still owes the typed recursive wire codec/parity boundary; the current Node boundary is the actual `assertPublicSsrSnapshot` export used by `renderPublicSsrDocument` and document serialization.
- open `UserMetadata`/`CurrentUser` values retain recursively JSON-compatible Auth0 object semantics through `JsonObject`; no current recursive runtime validator is claimed. `UserUpdatePayload` separately models only sanitized consumed fields, while `sanitizeUserUpdate` continues to ignore raw HTTP extras/invalid values. Account-deletion raw input extras remain ignored, while its output is exactly `{ status: "complete" }`.
- `PublicApiOperation.requestExample` uses the canonical recursive JSON domain for the concrete source-owned examples in the unchanged `publicApiOperations` manifest, evidenced by OpenAPI and JSON-contract tests.
- `SeoMetadata.schema` uses the recursive JSON domain produced by the existing shared constructors and client leaderboard constructor; no invented closed schema is claimed. `SeoRouteTerminal.mates` retains its exact non-transport, cardinality-only `unknown[]` exception.
- callable `unknown` is a boundary input requiring validator evidence. Callable `any` is allowed only through the explicit non-data exception; data `any` is unsupported.
- binding-scoped `RuntimeCandidate<path#binding>` labels are inventory tracking identities only; P4 must not emit them as Rust or wire types.
- `Date`, Luxon `DateTime`, React, `Promise`, `Uint8Array`, `URL`, and `Buffer` are explicitly mapped or retained behind a callable boundary per binding.
- numeric P4 decisions remain field/domain driven rather than a global `number` guess: `ssrValidation.ts` proves finite JSON numbers and ISO/calendar checks; `leaderboardAutomaticContracts.ts` proves uint32, safe-integer, E7, byte, and millisecond bounds; `leaderboardAutomaticClock.ts` proves safe monotonic/server/wall milliseconds; `fares.ts` proves positive-integer/non-negative finite fare domains; and `alertSubscriptions.ts` proves weekday/time seconds plus regex-only alert dates. Exact optionality comes from AST question tokens because `exactOptionalPropertyTypes` is disabled.
- Pacific 03:00/15:00 and DST behavior remains source/test evidence in `ssrRefreshWindow.ts`, `ssrSailingDay.ts`, and their tests; P2 does not relabel date-only strings as instants.

## Raw JSON

| path | classification | review reason |
| --- | --- | --- |
| `shared/data/camera-detection-areas.json` | `data` | Canonical shared application data is tracked as reviewed raw JSON. |
| `shared/data/cameras.json` | `data` | Canonical shared application data is tracked as reviewed raw JSON. |
| `shared/data/nws-geography.json` | `data` | Checked-in official terminal, route and NWS zone footprints support conservative geographic qualification; the offline geography checker verifies provenance, crossings and terminal coverage. |
| `shared/data/route-terminal-ids.json` | `data` | Canonical shared application data is tracked as reviewed raw JSON. |
| `shared/data/terminals.json` | `data` | Canonical shared application data is tracked as reviewed raw JSON. |
| `shared/data/vessels.json` | `data` | Canonical shared application data is tracked as reviewed raw JSON. |
| `shared/data/wsf-core.json` | `data` | Canonical shared application data is tracked as reviewed raw JSON. |
| `shared/fixtures/leaderboard-automatic-payload-digest-v1.json` | `fixture` | Versioned shared parity fixture is tracked as reviewed raw JSON. |
| `shared/fixtures/leaderboard-automatic-trusted-clock-v1.json` | `fixture` | Versioned shared parity fixture is tracked as reviewed raw JSON. |
| `shared/tsconfig.json` | `config` | Shared TypeScript project configuration is tracked as reviewed raw JSON. |

Raw JSON discovery has no directory allowlist. Every current file, including `shared/tsconfig.json`, has a reviewed data/fixture/config row; a new JSON file is added unclassified and fails review.

## Commands

`node scripts/inventory-shared-types.mjs --check` is the default and makes no changes. `node scripts/inventory-shared-types.mjs --update` refreshes discovery while preserving same-ID review decisions; it exits unsuccessfully when review work remains.
