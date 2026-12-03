#!/usr/bin/bash
# compare current middleware and the staged rust policy in private namespaces
set -Eeuo pipefail
test "$#" -eq 0
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
bwrap=/usr/bin/bwrap
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" |
  sha256sum --check --status
temp="$(mktemp -d /dev/shm/ferry-http-policy.XXXXXXXX)"
# remove only this run's bounded memory directory
trap 'find "$temp" -depth -delete' EXIT
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TMPDIR="$temp" NODE_DISABLE_COMPILE_CACHE=1)
"${clean[@]}" "$node" "$repo/rust/src/discovery/generate-robots.cjs" --check
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$here/policy_oracle.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$here/policy_oracle.rs" -o "$temp/policy.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$here/policy_oracle.rs" -o "$temp/tests"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings "$here/policy_oracle.rs" -o "$temp/oracle"
isolate=(/usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs /usr/bin/unshare --user --map-current-user --net --pid --fork)
"${clean[@]}" "${isolate[@]}" "$temp/tests"
"${clean[@]}" "${isolate[@]}" "$temp/oracle" > "$temp/rust.txt"

# use read-only source inputs and no application entrypoint or network
"${clean[@]}" /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs "$bwrap" \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 1048576 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --dev /dev \
  --ro-bind "$node" "$node" --chdir /fixture \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$repo/server/server.ts" /fixture/server.ts \
  --ro-bind "$repo/server/lib/serverRuntime.ts" /fixture/serverRuntime.ts \
  --ro-bind "$repo/server/lib/httpCachePolicy.ts" /fixture/httpCachePolicy.ts \
  --ro-bind "$repo/server/lib/httpSecurity.ts" /fixture/httpSecurity.ts \
  --ro-bind "$repo/server/lib/httpApiPolicy.ts" /fixture/httpApiPolicy.ts \
  --ro-bind "$repo/server/controllers/api/index.ts" /fixture/apiRouter.ts \
  --ro-bind "$repo/server/controllers/api/ota.ts" /fixture/ota.ts \
  --ro-bind "$here/node-policy-oracle.cjs" /fixture/node-policy-oracle.cjs \
  --ro-bind "$here/policy_cases.tsv" /fixture/policy_cases.tsv \
  --ro-bind "$here/api_policy_cases.tsv" /fixture/api_policy_cases.tsv \
  --ro-bind "$here/origin_policy_cases.tsv" /fixture/origin_policy_cases.tsv \
  --ro-bind "$here/node-static-range-oracle.cjs" /fixture/node-static-range-oracle.cjs \
  --ro-bind "$here/static_range_cases.tsv" /fixture/static_range_cases.tsv \
  --ro-bind "$here/static_asset_cases.tsv" /fixture/static_asset_cases.tsv \
  --ro-bind "$here/node-buffered-response-oracle.cjs" /fixture/node-buffered-response-oracle.cjs \
  --ro-bind "$here/buffered_response_cases.tsv" /fixture/buffered_response_cases.tsv \
  --ro-bind "$here/node-http-date-oracle.cjs" /fixture/node-http-date-oracle.cjs \
  --ro-bind "$here/http_date_cases.tsv" /fixture/http_date_cases.tsv \
  --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- "$node" --max-old-space-size=96 /fixture/node-policy-oracle.cjs > "$temp/node.txt"
diff -u --label node --label rust "$temp/node.txt" "$temp/rust.txt"
printf 'Node/Rust early middleware matched: %s cases\n' "$(wc -l < "$here/policy_cases.tsv")"
printf 'Node/Rust ordinary API policy matched: %s cases\n' "$(wc -l < "$here/api_policy_cases.tsv")"
printf 'Node/Rust CORS and origin guards matched: %s cases\n' "$(wc -l < "$here/origin_policy_cases.tsv")"
printf 'Node/Rust static range and read bounds matched: %s cases\n' "$(wc -l < "$here/static_range_cases.tsv")"
printf 'Node/Rust static preconditions and cache validation matched: %s cases\n' "$(wc -l < "$here/static_asset_cases.tsv")"
printf 'Node/Rust buffered response freshness, ETag and framing matched: %s cases\n' "$(wc -l < "$here/buffered_response_cases.tsv")"
printf 'Node/Rust classified HTTP/ISO dates matched: %s cases (%s explicitly deferred legacy cases)\n' \
  "$(grep -c $'\tcomparable\t' "$here/http_date_cases.tsv")" \
  "$(grep -c $'\tdeferred-' "$here/http_date_cases.tsv")"
printf 'Node/Rust emitted Last-Modified dates matched: %s cases\n' "$(grep -c $'\temit\t' "$here/http_date_cases.tsv")"
