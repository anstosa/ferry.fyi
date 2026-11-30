#!/usr/bin/bash
# compare the fixed node ingress witness with the dependency-free rust adapter
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
oracle="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/html-ingress-utf8-oracle-v1.cjs"
temp="$(mktemp -d /dev/shm/ferry-html-ingress.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  62a3d204af49ee3555dc7f959876912736050e976f2bfa9cd42a5d333aedebb8 "$oracle" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
source="$here/html_ingress_utf8.rs"
replay="$here/html_ingress_utf8_replay.rs"
extern="html_ingress_utf8=$temp/libhtml_ingress_utf8.rlib"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$source" "$replay"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$source" -o "$temp/unit.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$source" -o "$temp/unit"
"${clean[@]}" "$rust/rustc" --edition 2024 -C opt-level=3 -D warnings --crate-type rlib \
  --crate-name html_ingress_utf8 "$source" -o "$temp/libhtml_ingress_utf8.rlib"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  --extern "$extern" "$replay" -o "$temp/replay.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 -C opt-level=3 -D warnings --extern "$extern" \
  "$replay" -o "$temp/replay"

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
sandbox=(/usr/bin/env -i /usr/bin/timeout 20s /usr/bin/prlimit --fsize=65536 --core=0 --cpu=10 --nofile=128 --
  /usr/bin/setpriv --no-new-privs /usr/bin/bwrap
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts
  --die-with-parent --new-session --clearenv --size 16777216 --tmpfs /
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin
  --proc /proc --dev /dev --chdir /fixture
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" --setenv PATH /usr/bin:/bin
  --setenv TZ UTC --setenv LC_ALL C)
scope="$(cat <<'INNER'
# require the expected isolation before any witness runs
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home -a ! -e /etc -a ! -e /mnt -a ! -e /run
exec "$@"
INNER
)"
"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$oracle" /fixture/oracle.cjs \
  --ro-bind "$repo/server/lib/wsf/ticket.ts" /fixture/server/lib/wsf/ticket.ts \
  --ro-bind "$repo/server/lib/wsf/tidalCancellations.ts" /fixture/server/lib/wsf/tidalCancellations.ts \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" witness /witness/node --max-old-space-size=96 /fixture/oracle.cjs \
  > "$temp/node.tsv"
# pin the observed outputs as well as the witness so dropped cases cannot pass replay
test "$(wc -l < "$temp/node.tsv")" -eq 30
printf '%s  %s\n' d209a9132d95cff013c1f32cf4b23a9cdaef3973c397d9010795dd47503bae28 "$temp/node.tsv" |
  sha256sum --check --status
"${sandbox[@]}" --ro-bind "$temp/unit" /fixture/unit \
  -- /usr/bin/bash -Eeuc "$scope" unit /fixture/unit --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/node.tsv"
sha256sum "$temp/node.tsv" | cut -d' ' -f1
