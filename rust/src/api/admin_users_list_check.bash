#!/usr/bin/bash
# verify the isolated owner-authorized admin directory and source closure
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
temp="$(mktemp -d /dev/shm/ferry-admin-users-list.XXXXXXXX)"
# retire only bounded artifacts from this run
trap 'find "$temp" -depth -delete' EXIT
clean=(/usr/bin/env -i PATH="$rust:/usr/bin:/bin" LC_ALL=C NODE_DISABLE_COMPILE_CACHE=1 TMPDIR="$temp")
isolate=(/usr/bin/timeout 30s /usr/bin/setpriv --no-new-privs)
cd "$repo"
"${clean[@]}" "${isolate[@]}" "$node" \
  "$repo/rust/tools/generate-admin-contract.mjs" --check
# retain the route-specific privacy and paging shape guard
"${clean[@]}" "${isolate[@]}" "$node" \
  "$here/admin_users_list_contract_generator.mjs" --check
"${clean[@]}" "${isolate[@]}" "$node" --test \
  "$here/admin_users_list_contract_generator.test.mjs"
"${clean[@]}" "$node" --check "$here/admin_users_list_node_oracle.cjs"
"${clean[@]}" "${isolate[@]}" "$node" "$here/admin_users_list_node_oracle.cjs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check \
  "$here/admin_users_list.rs" \
  "$repo/rust/src/contract/generated_admin.rs" \
  "$here/admin_users_list_generated.rs" \
  "$here/admin_users_list_tests.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$here/admin_users_list_tests.rs" -o "$temp/admin-users-list.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$here/admin_users_list_tests.rs" -o "$temp/admin-users-list"
"${clean[@]}" /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs \
  /usr/bin/unshare --user --map-current-user --net --pid --fork \
  "$temp/admin-users-list"
