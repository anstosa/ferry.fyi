#!/usr/bin/bash
# compare pure rust school-year selection with the installed typescript behavior
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
oracle="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/ospi-school-break-oracle-v1.cjs"
ts_file=server/lib/demandEvents/updateSchoolBreakEvents.ts
temp="$(mktemp -d /dev/shm/ferry-ospi-school.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  e370215a3fd449b7347de48279a8053d152121f04faf5e9aa85d7cef851f4819 "$repo/$ts_file" \
  48a83352d169e2eeae1b8fe0423a2ca739c2b5e12fdfda787d968f3852d868bc "$oracle" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
deps=(-L "dependency=$temp")
source="$here/ospi_school_breaks.rs"
replay="$here/ospi_school_break_replay.rs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$source" "$replay"
# compile the already validated parser stages and the pure school-year boundary
for name in html_text_stack html_formatter_home_tree html_nowrap_layout html_native_lexer \
  html_ingress_utf8 html_formatter_postlexical html_nowrap_document html_native_formatter ospi_school_breaks; do
  "${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
    "${deps[@]}" "$here/$name.rs" -o "$temp/lib$name.rlib"
  deps+=(--extern "$name=$temp/lib$name.rlib")
done
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "${deps[@]}" "$source" -o "$temp/units.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "${deps[@]}" "$source" -o "$temp/units"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  "${deps[@]}" "$replay" -o "$temp/replay.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings -C opt-level=3 \
  "${deps[@]}" "$replay" -o "$temp/replay"

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
sandbox=(/usr/bin/env -i /usr/bin/timeout 20s /usr/bin/prlimit --fsize=196608 --core=0 --cpu=10 --nofile=128 --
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
  --ro-bind "$repo/$ts_file" "/fixture/$ts_file" \
  --ro-bind "$repo/package.json" /fixture/package.json \
  --ro-bind "$repo/yarn.lock" /fixture/yarn.lock --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/node.tsv"
# require the full received-byte and ordered selection transcript
printf '%s  %s\n' 65d9ab22259d93172f7274f756a1d6ca150df37e1c74a8f01414c60207e3fb06 "$temp/node.tsv" |
  sha256sum --check --status

"${sandbox[@]}" --ro-bind "$temp/units" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/node.tsv" > "$temp/replay.txt"
grep -Fx 'matched 21 OSPI school-year plans, 39 selected ranges and 1 marker errors' "$temp/replay.txt"
