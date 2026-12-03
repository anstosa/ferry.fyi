#!/usr/bin/bash
# compare the complete typed rust camera snapshot with the exact typescript construction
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
temp="$(mktemp -d /dev/shm/ferry-snapshot-camera-route-whole.XXXXXXXX)"
# remove only this run's bounded memory directory
trap 'find "$temp" -depth -delete' EXIT
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC TMPDIR="$temp" NODE_DISABLE_COMPILE_CACHE=1)
module="$here/snapshot_camera_route.rs"
oracle="$here/snapshot_camera_route_oracle.rs"
tests="$here/snapshot_camera_route_tests.rs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$module" "$oracle" "$tests"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$oracle" -o "$temp/snapshot.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$oracle" -o "$temp/tests-debug"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings -O \
  "$oracle" -o "$temp/tests-optimized"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings \
  "$oracle" -o "$temp/oracle"
isolate=(/usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs /usr/bin/unshare --user --map-current-user --net --pid --fork)
"${clean[@]}" "${isolate[@]}" "$temp/tests-debug"
"${clean[@]}" "${isolate[@]}" "$temp/tests-optimized"

# expose only exact source modules, compiler packages, Luxon and the closed oracle
fixture=(/usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs "$bwrap"
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts
  --die-with-parent --new-session --clearenv --size 1048576 --tmpfs /
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --dev /dev
  --ro-bind "$node" "$node" --chdir /fixture
  --ro-bind "$repo/node_modules" /fixture/node_modules
  --ro-bind "$repo/server/ssr/publicSnapshot.ts" /fixture/publicSnapshot.ts
  --ro-bind "$repo/shared/contracts/ads.ts" /fixture/ads.ts
  --ro-bind "$repo/shared/lib/seo.ts" /fixture/seo.ts
  --ro-bind "$repo/shared/lib/ssrAdPlacement.ts" /fixture/ssrAdPlacement.ts
  --ro-bind "$repo/shared/lib/ssrRoutes.ts" /fixture/ssrRoutes.ts
  --ro-bind "$here/snapshot_camera_route_node_fixture.cjs" /fixture/snapshot_camera_route_node_fixture.cjs
  --setenv LC_ALL C --setenv TZ UTC --setenv NODE_DISABLE_COMPILE_CACHE 1
  -- "$node" --max-old-space-size=128 /fixture/snapshot_camera_route_node_fixture.cjs)
"${clean[@]}" "${fixture[@]}" --inputs > "$temp/inputs.txt"
"${clean[@]}" "${fixture[@]}" --observe > "$temp/node.txt"
"${clean[@]}" "${isolate[@]}" "$temp/oracle" < "$temp/inputs.txt" > "$temp/rust.txt"
diff -u --label node --label rust "$temp/node.txt" "$temp/rust.txt"
printf 'Node/Rust complete SSR camera snapshot matched: %s cases\n' "$(wc -l < "$temp/inputs.txt")"
(
  cd "$repo"
  sha256sum \
    server/ssr/publicSnapshot.ts \
    shared/contracts/ads.ts \
    shared/lib/seo.ts \
    shared/lib/ssrAdPlacement.ts \
    shared/lib/ssrRoutes.ts \
    rust/src/ssr/snapshot_camera_frames_projection.rs \
    rust/src/ssr/snapshot_camera_frames_source.rs \
    rust/src/ssr/snapshot_camera_route_sources.rs \
    rust/src/ssr/snapshot_json.rs
)
