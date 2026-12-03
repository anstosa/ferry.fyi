#!/usr/bin/bash
# verify lost parser information and compare rust layout against the real node builder
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
ref="$repo/.omx/performance/backend/rust-rewrite-20261113/p3"
topology="$ref/html-text-parser-boundary-node-v1.cjs"
builder="$ref/html-nowrap-builder-oracle-v1.cjs"
temp="$(mktemp -d /dev/shm/ferry-nowrap-layout.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  dcba8f61e1ca52601546d1f31b0973455d72d2f3c3504a3f2d8ae822dca35f8b "$topology" \
  e862d169ae761c1843f95d7f0cb1dc155cbf4bb08c7f4b7c97699908be62e26b "$builder" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
src="$here/html_nowrap_layout.rs"
replay="$here/html_nowrap_layout_replay.rs"
extern="html_nowrap_layout=$temp/libhtml_nowrap_layout.rlib"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$src" "$replay"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata "$src" -o "$temp/units.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$src" -o "$temp/units"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings -C opt-level=3 --crate-type rlib \
  --crate-name html_nowrap_layout "$src" -o "$temp/libhtml_nowrap_layout.rlib"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  --extern "$extern" "$replay" -o "$temp/replay.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings -C opt-level=3 \
  --extern "$extern" "$replay" -o "$temp/replay"

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
sandbox=(/usr/bin/env -i /usr/bin/timeout 20s /usr/bin/prlimit --fsize=65536 --core=0 --cpu=10 --nofile=128 --
  /usr/bin/setpriv --no-new-privs /usr/bin/bwrap
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts
  --die-with-parent --new-session --clearenv --size 16777216 --tmpfs /
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin
  --proc /proc --dev /dev --dir /fixture --chdir /fixture
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" --setenv PATH /usr/bin:/bin
  --setenv TZ UTC --setenv LC_ALL C)
scope="$(cat <<'INNER'
# require isolation before executing any fixture
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home -a ! -e /etc -a ! -e /mnt -a ! -e /run
unset HOST_NET HOST_PID
exec "$@"
INNER
)"
ref_scope=("${sandbox[@]}"
  --ro-bind "$node" /witness/node
  --ro-bind "$repo/node_modules" /fixture/node_modules
  --ro-bind "$repo/package.json" /fixture/package.json
  --setenv NODE_DISABLE_COMPILE_CACHE 1)
"${ref_scope[@]}" --ro-bind "$topology" /fixture/oracle.cjs \
  --ro-bind "$repo/server/ssr/publicSnapshot.ts" /fixture/server/ssr/publicSnapshot.ts \
  --ro-bind "$repo/server/models/Bulletin.ts" /fixture/server/models/Bulletin.ts \
  --ro-bind "$repo/server/lib/demandEvents/updateSchoolBreakEvents.ts" /fixture/server/lib/demandEvents/updateSchoolBreakEvents.ts \
  -- /usr/bin/bash -Eeuc "$scope" parser-witness /witness/node --max-old-space-size=192 /fixture/oracle.cjs > "$temp/topology.jsonl"
"${ref_scope[@]}" --ro-bind "$builder" /fixture/oracle.cjs \
  -- /usr/bin/bash -Eeuc "$scope" layout-witness /witness/node --max-old-space-size=192 /fixture/oracle.cjs > "$temp/builder.tsv"
test "$(wc -l < "$temp/topology.jsonl")" -eq 5
test "$(grep -c $'^CASE\t' "$temp/builder.tsv")" -eq 20
# fail closed if either exact reference transcript changes
printf '%s  %s\n' \
  0891cc805125603fed171858f2bfc157e243313cb2f796d953bc81e0e0d39cff "$temp/topology.jsonl" \
  9fc1aeee7023e2d3de48134a16ac7d4aff86959302937b263238ab536f9858d9 "$temp/builder.tsv" |
  sha256sum --check --status
printf '%s\n' '5 equal-tree pairs distinguish the installed formatter output'

"${sandbox[@]}" --ro-bind "$temp/units" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/builder.tsv" > "$temp/replay.txt"
grep -Fx 'matched 20 no-wrap layout cases' "$temp/replay.txt"
