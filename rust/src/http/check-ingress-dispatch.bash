#!/usr/bin/bash
# compare the pure ingress selector with current inert express mount behavior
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
temp="$(mktemp -d /dev/shm/ferry-ingress-dispatch.XXXXXXXX)"
# remove only this run's bounded memory directory
trap 'find "$temp" -depth -delete' EXIT
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TMPDIR="$temp" NODE_DISABLE_COMPILE_CACHE=1)
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check \
  "$here/ingress_dispatch.rs" \
  "$here/ingress_dispatch_oracle.rs" \
  "$here/ingress_dispatch_tests.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$here/ingress_dispatch_oracle.rs" -o "$temp/ingress.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$here/ingress_dispatch_oracle.rs" -o "$temp/tests"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings \
  "$here/ingress_dispatch_oracle.rs" -o "$temp/oracle"
isolate=(/usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs /usr/bin/unshare --user --map-current-user --net --pid --fork)
"${clean[@]}" "${isolate[@]}" "$temp/tests"

# expose only current source, dependencies and the inert fixture without network
fixture=(/usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs "$bwrap"
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts
  --die-with-parent --new-session --clearenv --size 1048576 --tmpfs /
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --dev /dev
  --ro-bind "$node" "$node" --chdir /fixture
  --ro-bind "$repo/node_modules" /fixture/node_modules
  --ro-bind "$repo/server/server.ts" /fixture/server.ts
  --ro-bind "$repo/server/lib/serverRuntime.ts" /fixture/serverRuntime.ts
  --ro-bind "$repo/server/controllers/static/adReports.ts" /fixture/adReports.ts
  --ro-bind "$repo/server/controllers/revenueCatWebhook.ts" /fixture/revenueCatWebhook.ts
  --ro-bind "$repo/server/controllers/api/leaderboardAutomaticNative.ts" /fixture/leaderboardAutomaticNative.ts
  --ro-bind "$repo/shared/contracts/leaderboards.ts" /fixture/leaderboards.ts
  --ro-bind "$here/ingress_dispatch_node_fixture.cjs" /fixture/ingress_dispatch_node_fixture.cjs
  --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1
  -- "$node" --max-old-space-size=96 /fixture/ingress_dispatch_node_fixture.cjs)
"${clean[@]}" "${fixture[@]}" --inputs > "$temp/inputs.txt"
"${clean[@]}" "${fixture[@]}" --observe > "$temp/node.txt"
"${clean[@]}" "${isolate[@]}" "$temp/oracle" < "$temp/inputs.txt" > "$temp/rust.txt"
diff -u --label node --label rust "$temp/node.txt" "$temp/rust.txt"
printf 'Node/Rust top-level ingress selection matched: %s cases\n' "$(wc -l < "$temp/inputs.txt")"
