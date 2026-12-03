# Cargo target policy screen

### Direct declaration review

`audit_cargo_declarations.py` inventories the one explicit resolver-3 workspace root without running Cargo. It separates unused workspace catalog entries from actual declarations and keeps normal, build, dev, optional and target-specific rows. It records the alias and the registry package separately. For this lane, dependencies must have exact stable crates.io versions and disabled defaults; workspace inheritance can only add features and set optionality. Alternate sources, registry overrides and extra workspace members are outside the supported lane and are rejected.

```sh
# candidate author: submit the exact inventory for independent review
python3 -B rust/tools/audit_cargo_declarations.py inventory rust/Cargo.toml

# collector: verify against the separately reviewed bytes and digest before any capture
python3 -B rust/tools/audit_cargo_declarations.py verify rust/Cargo.toml reviewed-direct.json \
  --reviewed-sha256 "$INDEPENDENTLY_REVIEWED_DECLARATION_SHA256"
```

`verify` compares the complete canonical inventory and manifest hash. Pass that same manifest hash to the capture custody request; do not regenerate the expected review from the manifest during verification. Exit 2 means unsupported, invalid, or mismatched input. Exit 0 proves the submitted bytes match the independently supplied inventory, not that the reviewer's identity or approval was authenticated. The check does not evaluate target predicates, root-feature activation, Cargo configuration, or resolution, and always reports `admission_authorized: false`. The current manifest has no active root dependencies or reviewed production selection.

### Prepared registry archive readback

After separately approved acquisition, `audit_cargo_stage.py` can verify an already staged, flat directory of exact `.crate` files **before** Cargo is given those bytes. Supply canonical absolute paths and independently received hashes for the reviewed staging plan, manifest and version-4 lock:

```sh
python3 -B rust/tools/audit_cargo_stage.py --stage "$ABS_ARCHIVE_STAGE" \
  --plan "$ABS_STAGE_PLAN" --plan-sha256 "$REVIEWED_STAGE_PLAN_SHA256" \
  --manifest "$ABS_CARGO_TOML" --manifest-sha256 "$REVIEWED_MANIFEST_SHA256" \
  --lock "$ABS_CARGO_LOCK" --lock-sha256 "$REVIEWED_LOCK_SHA256"
```

The plan must match the whole registry lock cohort, including its package checksums, while the directory must contain only the prepared subset. The tool neither unpacks nor invokes Cargo. It reports compressed bytes, decoded tar bytes, logical regular-file bytes, and hashes of the packaged manifest and notice candidates. Declared license metadata and files named like notices are evidence for independent review, not an exhaustive inventory of obligations. Unsupported archive forms, input drift and limits fail with no receipt. Measured logical bytes exclude filesystem blocks and metadata, compiler output and Cargo cache overhead.

Use a private staging directory held immutable throughout review and later capture; this receipt is an observation of matched bytes, not a lock on the directory or ongoing source custody. Reuse the exact approved manifest and lock digests with the capture request. Exit 0 does not grant package admission, launch authority, source acquisition or retention permission. No inputs are downloaded or copied into a Cargo cache by this command.

For the prepared-manifest declaration check, add `--declarations "$ABS_DECLARATION_RECEIPT" --declarations-sha256 "$REVIEWED_DECLARATION_SHA256"`. The two options are required together. This binds every prepared identity, checksum, compressed size and role to the independently reviewed declaration receipt before opening any archive. Archive inspection compares the literal license string and the numeric optional `rust-version` from the packaged `Cargo.toml`, not `Cargo.toml.orig`. An absent declaration stays absent; a mismatch refuses the joined receipt. A matching receipt displays any packaged Rust floor and lists unresolved license declarations, while the plain v1 inventory output keeps its original shape. Both still report `license_review_complete: false`. This checks declared metadata only, not legal sufficiency, source build compatibility, actual linkage or release admission.

### Native sparse registry cache readback

`audit_cargo_sparse_cache.verify_sparse_cache(cache_root, lock_objects, cache_pins, config_sha256=...)` checks the exact sanitized directory at Cargo 1.97.1's canonical crates.io sparse index namespace. Supply the `(name, version) -> archive SHA-256` mapping from the independently pinned v4 lock after removing its one local root. Supply independent pins for the public registry `config.json` and each entire native cache file. The tool requires exact sharded file membership and no aliases, checks cache framing and selected index-row checksums, and preserves digests and reported MSRV/yank fields for those rows. A pinned file may include older versions, but unselected history is not reported as an activated dependency.

The limits are 8 MiB per package history, 256 KiB per version's JSON, and 64 MiB for all metadata files including `config.json`. Each read receives at most the remaining aggregate allowance. The lock cohort includes packages whose archives are not prepared: for example, the measured framed `web-sys` index requires about 4.33 MiB. A limit failure does not authorize trimming history or widening acquisition/storage scope.

The index's registry `config.json` is not Cargo's `.cargo/config*`; no registry replacement is accepted by the capture library. Keep the archive stage and sparse index mounted read-only, with any extracted sources and Cargo bookkeeping in a fresh private home. The readback does not rebuild cache records, validate every dependency/feature field, authenticate registry provenance, authorize a launch, or imply that the Cargo-selected graph is admissible.

`audit_cargo_source_join.reconcile(stage_receipt, sparse_receipt, manifest=..., lock=...)` checks the in-memory results of both verified readers against the same independently pinned manifest and Cargo.lock bytes. It requires a declaration-checked stage, matches the complete native sparse selection to the exact v4 lock, and checks each prepared package's optional Rust floor and yank status against its archived manifest evidence. It does not authenticate detached receipts, prove source/cache custody, or launch Cargo. Keep the validated inputs immutable through the subsequent capture.

Run `bash rust/tools/check_cargo_canonical_cache.bash` to test this join and the frozen capture using one generated package and the pinned Cargo binary. Two independent mismatch controls must refuse before any observation-phase Cargo launch. This is an isolated fixture, not the acquisition or production capture launcher. It publishes a small summary, not raw captured streams.

### Resolved target graph

`audit_cargo_targets.py` is a **read-only screen**, not a dependency admission tool. It requires Python 3.11+ and no third-party packages. It does not run Cargo.

After the selected sources and capture lane are approved, collect the following with the fingerprinted Cargo 1.97.1 binary from the directory containing the selected `Cargo.toml`. Use an independently reviewed collector that records Cargo's identity/version, controlled configuration/environment, original stderr, and before/after manifest and lock hashes. Do not use a source substitution, a partial graph, or unapproved downloads to prepare production evidence.

```sh
cargo tree --manifest-path Cargo.toml --package <package> --frozen \
  --target <target> --no-default-features --features production \
  --edges <edges> --no-dedupe --prefix none --format '{p}|{f}' --charset ascii --color never
```

Collect unmodified stdout for each combination of targets `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu` and edge views `normal` and `normal,build`. The screen allows up to 4 MiB for each complete tree and 1 MiB for each metadata file (manifest, lock, receipt). These are read limits, not permission to capture or retain data. If an input exceeds its limit, hold the evidence rather than truncating, deduplicating, or partially parsing it. The screen receipt is JSON with:

- `schema: 1`, exact `cargo_version` output without its final newline, `cargo_sha256`, absolute canonical `cwd`, `manifest_sha256`, and `lock_sha256`.
- `targets` keyed by those two target triples, each with the two edge views. Each view holds the exact `argv` array starting with `"tree"`, the exit `status`, and `stdout_sha256`.

```sh
python3 rust/tools/audit_cargo_targets.py --cargo-sha256 "$REVIEWED_CARGO_SHA256" \
  rust/Cargo.toml rust/Cargo.lock receipt.json \
  x86-normal.txt x86-full.txt arm-normal.txt arm-full.txt
```

Exit 0 means the screen found none of its listed conditions; exit 1 means one or more findings; exit 2 means invalid or mismatched input. The screen allows one local root package and canonical crates.io lock identities only. A dormant lock entry is not an active dependency. Required runtime dependencies must appear in the normal view; the broader view also checks build dependencies for forbidden packages and features. Every normal row must appear in the broader view with the same package, version, and feature set. Feature order and repeated identical rows do not matter; a separate build feature set does not replace a normal row.

The reviewed timezone lane requires one active Jiff `0.2.46` and one `jiff-core` in the `0.1` series at `0.1.8` or later. Every normal Jiff row must have `alloc,std,tz-system,tzdb-zoneinfo`; every normal core row must have `alloc,std`. A narrower independent build context is allowed, but defaults, static or bundled timezone data and the alternative concatenated database are outside this lane. The broader view screens those extras even when the normal view is clean. Keeping the exact Jiff check aligned with the inactive workspace candidate is covered by a unit test.

Exact pins and floors are preliminary checks, not a version allowlist or an admission. This correlates trusted captures with exact input bytes; it does not authenticate a receipt, approve an exact graph, or verify archive checksums against source bytes. Cargo's reported trees are not a substitute for the actual build, ARM64 linkage, effective runtime timezone, or source, license, and advisory review.

### Capture custody library

`cargo_capture_custody.collect(request, invoke)` packages the exact version command and the four frozen tree views into one in-memory bundle. The request supplies independently reviewed manifest, lock, Cargo, and rustc fingerprints. The library requires nonoverlapping workspace and private-state paths, rechecks the inputs on both sides of each invocation, and refuses either Cargo config filename in the ancestor search and both the configured and conventional Cargo homes. It refuses the presence of Cargo credentials without reading them. It passes only a fixed environment and the bounded command to the supplied launcher. The returned bundle contains original stdout and stderr, before/after hashes, and a receipt compatible with the read-only screen. A malformed or incomplete matrix is withheld; valid evidence with policy findings remains evidence, not admission.

This is **not a launcher or a source/cache verifier**. The library has no command-line execution path and does not write a bundle. An independently authorized launcher must enforce the exact command and environment, immutable inputs, process custody, output caps, network isolation, approved registry inputs and retention policy. Matching filesystem snapshots cannot prove those conditions during execution. The screen uses schema 1 fields; the added custody and stderr fields are for the independent capture review and do not grant any authority. The real-Cargo test runs only its own dependency-free scratch fixture, not the pending production collector.

### Complete bundle readback

`verify_cargo_capture_custody.verify(bundle, expected, receipt_sha256=...)` checks the full in-memory bundle. Supply the reviewed capture request and a receipt digest received through a trusted channel; deriving them from the bundle being checked would not establish custody. Unlike the stdout-only policy screen, readback checks the separate version command, all five stderr streams, exact commands and byte lengths, every before/after fingerprint, and the fixed environment and config-candidate declarations. It rejects malformed or mismatched evidence without launching Cargo or opening any recorded path. The result reports `custody_consistent: true` separately from any dependency-policy findings and always has `admission_authorized: false`. Consistency does not prove that directories were isolated or config files were absent, or that the launcher or the package bytes were trusted.

## Current Node behavior cases

`node scripts/inventory-backend-operations.mjs` checks the [canonical reviewed cases](../../tests/fixtures/backend-operations/node-case-reviews.json) and generated operation inventory. Each reference identifies a literal Vitest suite and case, the test file's exact bytes, and the behavior to preserve. A missing, stale, or ambiguous reference fails generation. Add a reference only after reading the assertions and confirming that they exercise the operation. Generic inventory tests do not count. This check parses source; it does not execute the referenced tests or prove live runtime or Rust parity.

On the validation host, `bash rust/tools/check_node_case_v5_adopted.bash` verifies the exact adopted v5 checkout: operations, effects, shared types, startup witness, targeted TypeScript, and five static test suites in private network and process namespaces. It does not write canonical files or run the app.

The old `node-parity-cases.json` registry, `audit_node_cases.mjs`, detached v5 preview, and `check_node_case_v5_closure.bash` support the historical **v4** migration. They intentionally refuse the adopted v5 inputs and do not serve as the current review authority.

On the validation host, `bash rust/tools/check_node_admin_job_cases.bash` runs the fixed subset of mocked admin and job suites. Pass `--owner` for owner authorization and mutation contracts, `--public-read` for the public API and raw-webhook fixtures, `--edge` for camera debugger, native method, and iOS identity fixtures, `--lifecycle` for leaderboard, supporter, SSR, private run details, and job dispatch tests, or `--job-tail` for ad cleanup, WSF seed and estimate dispatch, fare catalog warming, and RevenueCat acknowledgment. Each batch emits the Vitest JSON report on stdout and uses private network and process namespaces, read-only inputs, and bounded temporary output. Test failures retain their nonzero status. No batch runs the full registry, application bootstrap, a database, or a performance benchmark.
