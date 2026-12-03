#!/usr/bin/bash
# verify isolated owner-authorized ad inventory against current Node source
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
temp="$(mktemp -d /dev/shm/ferry-admin-ad-inventory.XXXXXXXX)"
# retire only bounded artifacts from this run
trap 'find "$temp" -depth -delete' EXIT
clean=(/usr/bin/env -i PATH="$rust:/usr/bin:/bin" LC_ALL=C NODE_DISABLE_COMPILE_CACHE=1 TMPDIR="$temp")
isolate=(/usr/bin/timeout 20s /usr/bin/setpriv --no-new-privs)
cd "$repo"
"${clean[@]}" "$node" --check "$here/admin_ad_inventory_node_oracle.cjs"
"${clean[@]}" "${isolate[@]}" "$node" "$here/admin_ad_inventory_node_oracle.cjs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check \
  "$here/admin_ad_inventory_route.rs" "$here/admin_ad_inventory_tests.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$here/admin_ad_inventory_tests.rs" -o "$temp/admin-ad-inventory.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$here/admin_ad_inventory_tests.rs" -o "$temp/admin-ad-inventory"
"${clean[@]}" /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs \
  /usr/bin/unshare --user --map-current-user --net --pid --fork "$temp/admin-ad-inventory"
