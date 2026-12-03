#!/usr/bin/bash
# observe the mounted probe dispatcher against the accepted static inventory
set -Eeuo pipefail
test "$#" -eq 0
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
bwrap=/usr/bin/bwrap
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
receipt="$repo/.omx/performance/backend/rust-rewrite-20261113/p2/operations-v5-canonical-adoption-v1.json"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  c4b2d657c256caf01d953c8a0e8649ca5e24693280786e1d5f83cd66599feb09 "$receipt" |
  sha256sum --check --status

temp="$(mktemp -d /dev/shm/ferry-options-inventory.XXXXXXXX)"
# retire only this run's generated projections and executables
trap 'find "$temp" -depth -delete' EXIT

# use the adopted inputs read-only and give the fixture no sockets or ambient environment
/usr/bin/env -i /usr/bin/timeout 12s /usr/bin/setpriv --no-new-privs "$bwrap" \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 1048576 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --dev /dev \
  --ro-bind "$node" "$node" --chdir /fixture \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$receipt" /fixture/adoption.json \
  --ro-bind "$repo/tests/fixtures/backend-operations/inventory.json" /fixture/inventory.json \
  --ro-bind "$repo/shared/contracts/backendOperations.ts" /fixture/backendOperations.ts \
  --ro-bind "$repo/server/server.ts" /fixture/app.ts \
  --ro-bind "$repo/server/lib/serverRuntime.ts" /fixture/probes.ts \
  --ro-bind "$repo/server/lib/httpSecurity.ts" /fixture/security.ts \
  --ro-bind "$repo/server/lib/httpTelemetry.ts" /fixture/telemetry.ts \
  --ro-bind "$repo/server/lib/httpApiPolicy.ts" /fixture/apiPolicy.ts \
  --ro-bind "$repo/server/lib/httpCachePolicy.ts" /fixture/cache.ts \
  --ro-bind "$here/preview_probe_options_inventory.cjs" /fixture/preview_probe_options_inventory.cjs \
  --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- "$node" --max-old-space-size=96 /fixture/preview_probe_options_inventory.cjs > "$temp/preview.json"

# reuse the actual Rust router policies; never infer Rust parity from Node replay alone
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TMPDIR="$temp")
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$here/probe_options_inventory_projection.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  "$here/probe_options_inventory_projection.rs" -o "$temp/probe.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings \
  "$here/probe_options_inventory_projection.rs" -o "$temp/projection"
projection=".observations[] as \$profile | (\$profile.observed[], \$profile.conditional[]) |
  [\$profile.environment, \$profile.forwardedHttps, .canonicalPath, .target, (.method // \"OPTIONS\"),
    (.ready // false), (.ifNoneMatch // \"-\"), (.cacheControl // \"-\")]"
jq -rc "$projection | @tsv" "$temp/preview.json" > "$temp/input.tsv"
jq -rc "$projection as \$input |
  \$input + [.response.status, .response.body, (.response.allow // \"-\"),
    (.response.contentType // \"-\"), (.response.contentLength // \"-\"),
    (.response.cacheControl // \"-\"), (.response.etag // \"-\"), (.response.retryAfter // \"-\"),
    (.response.hsts // \"-\"), (if \$input[4] == \"OPTIONS\" then .response.nosniff else \"-\" end),
    (.response.location // \"-\"), (.readinessChecks // 0)] | @tsv" \
  "$temp/preview.json" > "$temp/node.tsv"
"${clean[@]}" /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs \
  /usr/bin/unshare --user --map-current-user --net --pid --fork "$temp/projection" \
  < "$temp/input.tsv" > "$temp/rust.tsv"
diff -u --label node --label rust "$temp/node.tsv" "$temp/rust.tsv"
jq --argjson cases "$(wc -l < "$temp/rust.tsv")" \
  '([.observations[].observed | length] | add) as $options |
    . + {rustParity: {optionsCases: $options, conditionalCases: ($cases - $options),
      scope: "isolated pre-redirect probe projection"}}' "$temp/preview.json"
