#!/usr/bin/bash
set -Eeuo pipefail
[[ $# == 0 ]]
ulimit -c 0

# pin the existing local compilers without resolving Cargo dependencies
here=$(realpath -- "$(dirname -- "${BASH_SOURCE[0]}")")
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
node=/home/ubuntu/n/bin/node
printf '%s  %s\n' \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" |
  sha256sum --check --status
scratch=$(mktemp -d /dev/shm/ferry-bulletin-refresh.XXXXXXXX)
# remove only temporary output from this invocation
trap 'find "$scratch" -depth -delete' EXIT
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C NODE_DISABLE_COMPILE_CACHE=1 TMPDIR="$scratch")
isolated=(/usr/bin/timeout 20s /usr/bin/setpriv --no-new-privs /usr/bin/unshare --user --map-current-user --net --pid --fork)

"${clean[@]}" "${isolated[@]}" "$node" "$here/request_refresh_node_oracle.cjs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check --config skip_children=true \
  "$here/request_refresh_flight.rs" "$here/bulletin_refresh.rs" "$here/bulletin_refresh_tests.rs" \
  "$here/vessel_refresh.rs" "$here/vessel_refresh_tests.rs" "$here/vessels.rs"
# mount the same request-flight owner once beside the actual bulletin route
printf '#[path = "%s"] pub mod request_refresh_flight;\n#[path = "%s"] pub mod bulletin_refresh;\n' \
  "$here/request_refresh_flight.rs" "$here/bulletin_refresh.rs" > "$scratch/bulletin-root.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings \
  --emit=metadata "$scratch/bulletin-root.rs" -o "$scratch/bulletin.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$scratch/bulletin-root.rs" -o "$scratch/bulletin"
"${clean[@]}" "${isolated[@]}" "$scratch/bulletin"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings \
  --emit=metadata "$here/vessel_refresh_tests.rs" -o "$scratch/vessel.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$here/vessel_refresh_tests.rs" -o "$scratch/vessel"
"${clean[@]}" "${isolated[@]}" "$scratch/vessel"
