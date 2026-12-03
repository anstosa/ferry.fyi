#!/usr/bin/bash
# compare the source-order rust stack with the installed formatter parser's direct callbacks
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
oracle="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/html-text-stack-oracle-v1.cjs"
temp="$(mktemp -d /dev/shm/ferry-html-text-stack.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  39e600484f4d19de53f323fb61095baa3e3ee9f3cdc64aaf3bae402c48fbaa5f "$oracle" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
src="$here/html_text_stack.rs"
replay="$here/html_text_stack_replay.rs"
extern="html_text_stack=$temp/libhtml_text_stack.rlib"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$src" "$replay"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata "$src" -o "$temp/units.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$src" -o "$temp/units"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings -C opt-level=3 --crate-type rlib \
  --crate-name html_text_stack "$src" -o "$temp/libhtml_text_stack.rlib"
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
# require isolated namespaces and no ambient home before each witness
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home -a ! -e /etc -a ! -e /mnt -a ! -e /run
unset HOST_NET HOST_PID
exec "$@"
INNER
)"
"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$oracle" /fixture/oracle.cjs \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$repo/package.json" /fixture/package.json \
  --ro-bind "$repo/yarn.lock" /fixture/yarn.lock --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/node.tsv"
test "$(grep -c $'^CASE\t' "$temp/node.tsv")" -eq 25
# bind every input and expected callback row before replaying the corpus
printf '%s  %s\n' 2725b7b29fcfc742015be84163e6a9e3ade4c57db3f43db4b905f0a201b518e5 "$temp/node.tsv" |
  sha256sum --check --status

"${sandbox[@]}" --ro-bind "$temp/units" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/node.tsv" > "$temp/replay.txt"
grep -Fx 'matched 25 stack cases and 113 handler callbacks' "$temp/replay.txt"
