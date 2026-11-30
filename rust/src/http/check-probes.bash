#!/usr/bin/bash
# build in bounded private memory and run without an external network
set -Eeuo pipefail
test "$#" -eq 0
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../../.." && pwd -P)"
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
node=/home/ubuntu/n/bin/node
bwrap=/usr/bin/bwrap
printf '%s  %s\n' \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" |
  sha256sum --check --status
temp="$(mktemp -d /dev/shm/ferry-rust-probes.XXXXXXXX)"
# remove only artifacts under this generated directory
trap 'rm -f -- "$temp/probes" "$temp/probes.rmeta"; rmdir -- "$temp"' EXIT
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TMPDIR="$temp")
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check \
  "$here/probe_fixture.rs" "$here/probes.rs" "$here/readiness.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$here/probe_fixture.rs" -o "$temp/probes.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$here/probe_fixture.rs" -o "$temp/probes"
"${clean[@]}" /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs \
  /usr/bin/unshare --user --map-current-user --net --pid --fork "$temp/probes"

# run the canonical node probe module alone without an app, pg or host sockets
/usr/bin/env -i /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs "$bwrap" \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 1048576 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
  --dev /dev --dir /tmp --chdir /fixture \
  --ro-bind "$node" "$node" \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$repo/server/lib/serverRuntime.ts" /fixture/serverRuntime.ts \
  --ro-bind "$here/node-probe-control.cjs" /fixture/node-probe-control.cjs \
  --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- "$node" --max-old-space-size=96 /fixture/node-probe-control.cjs
