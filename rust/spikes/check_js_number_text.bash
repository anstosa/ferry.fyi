#!/usr/bin/bash
# compare rust binary64 decimal strings with the pinned node number projection
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
node=/home/ubuntu/n/bin/node
unit="$here/js_number_text.rs"
replay="$here/js_number_text_replay.rs"
oracle="$here/js_number_text_oracle.cjs"
temp="$(mktemp -d /dev/shm/ferry-js-number.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  18bb5ac677226e0311214cc7075ada4e88e8af639db3d938d655f678006fc1a0 "$oracle" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
candidate=(--extern "js_number_text=$temp/libjs_number_text.rlib")
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$unit" "$replay"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings \
  --emit metadata "$unit" -o "$temp/units.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
  "$unit" -o "$temp/libjs_number_text.rlib"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings \
  "${candidate[@]}" --emit metadata "$replay" -o "$temp/replay.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$unit" -o "$temp/units"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "${candidate[@]}" "$replay" -o "$temp/replay-tests"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings -C opt-level=3 \
  "${candidate[@]}" "$replay" -o "$temp/replay"

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
sandbox=(/usr/bin/env -i /usr/bin/timeout 20s /usr/bin/prlimit --fsize=1048576 --core=0 --cpu=10 --nofile=128 --
  /usr/bin/setpriv --no-new-privs /usr/bin/bwrap
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts
  --die-with-parent --new-session --clearenv --size 16777216 --tmpfs /
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin
  --proc /proc --dev /dev --dir /fixture --chdir /fixture
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" --setenv PATH /usr/bin:/bin
  --setenv TZ UTC --setenv LC_ALL C)
scope="$(cat <<'INNER'
# require isolated namespaces and no ambient application configuration
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home -a ! -e /etc -a ! -e /mnt -a ! -e /run
unset HOST_NET HOST_PID
exec "$@"
INNER
)"
# witness actual radix-ten number strings without loading repository packages
"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$oracle" /fixture/oracle.cjs \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/oracle.tsv"
# require the exact pinned decimal witness
test "$(wc -l < "$temp/oracle.tsv")" -eq 16384
test "$(wc -c < "$temp/oracle.tsv")" -eq 634406
printf '%s  %s\n' 7960785af1d8998c8ae91813c893a40aace6bec74d3254af32a0ac4ccd306908 "$temp/oracle.tsv" |
  sha256sum --check --status

"${sandbox[@]}" --ro-bind "$temp/units" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay-tests" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" replay-units /fixture/tests --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/oracle.tsv" > "$temp/replay.txt"
grep -Fx 'matched 16384 JS number strings: 20 NaN, 2 infinite, 2 zero, 184 subnormal, 16176 normal; spellings 1194 fixed, 15168 scientific, 22 special' "$temp/replay.txt"
sha256sum "$temp/oracle.tsv" | cut -d' ' -f1
