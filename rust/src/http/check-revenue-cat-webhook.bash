#!/usr/bin/bash
# validate the raw controller and signature policy without production effects
set -Eeuo pipefail
test "$#" -eq 0
ulimit -c 0
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../../.." && pwd -P)"
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
node=/home/ubuntu/n/bin/node
printf '%s  %s\n' \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" |
  sha256sum --check --status

temp="$(mktemp -d /dev/shm/ferry-revenue-cat.XXXXXXXX)"
# remove only this run's private generated files
trap 'find "$temp" -depth -delete' EXIT
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TMPDIR="$temp" NODE_DISABLE_COMPILE_CACHE=1)
source_file="$here/revenue_cat_webhook_tests.rs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$source_file"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$source_file" -o "$temp/webhook.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$source_file" -o "$temp/webhook"
isolate=(/usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs /usr/bin/unshare --user --map-current-user --net --pid --fork)
"${clean[@]}" "${isolate[@]}" "$temp/webhook"
cd "$repo"
"${clean[@]}" TS_NODE_PROJECT=server/tsconfig.json "${isolate[@]}" \
  "$node" scripts/register-esbuild.js rust/src/http/revenue-cat-signature-node-oracle.cjs

# supertest binds only the generated namespace loopback with mocked persistence
"${clean[@]}" CI=1 DATABASE_URL=postgres://unused:unused@127.0.0.1:1/unused \
  /usr/bin/timeout 30s /usr/bin/setpriv --no-new-privs \
  /usr/bin/unshare --user --map-root-user --net --pid --fork /usr/bin/bash -eu -s -- "$node" <<'FIXTURE'
/usr/sbin/ip link set lo up
test "$(/usr/sbin/ip -o link show | wc -l)" -eq 1
exec "$1" node_modules/vitest/vitest.mjs run tests/server/revenuecat-webhook-route.test.ts
FIXTURE
