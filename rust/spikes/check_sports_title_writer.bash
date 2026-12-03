#!/usr/bin/bash
# compare legacy sports title writes with installed sequelize and pg
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
node=/home/ubuntu/n/bin/node
unit="$here/demand_event_persist.rs"
replay="$here/sports_title_writer_replay.rs"
oracle="$here/sports_title_writer_oracle.cjs"
model=server/models/DemandEvent.ts
helper=server/lib/demandEvents/persistDemandEvents.ts
migration=server/migrations/20260704000300-create-demand-events-and-forecast-calibrations.js
temp="$(mktemp -d /dev/shm/ferry-sports-title.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  c1a54a7df616adaa9229264d722eea7969bddd1baf14428c474955c0f77ba798 "$repo/$model" \
  d62169a112f59f3ce70eda3b09c25f1c0c9bbe71d7433c50294b25c696e610ff "$repo/$helper" \
  2dd3ec211a8ab06171127cacb84c6a941f4dbd911bc348dbd46d3a004950987b "$repo/$migration" \
  adb6ea5c5d6dddf5121eb72a3400ad4abcaeff94d1547535eaa2e8fc11018eb8 "$oracle" \
  7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1 "$repo/yarn.lock" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
candidate=(--extern "demand_event_persist=$temp/libdemand_event_persist.rlib")
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$unit" "$replay"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings \
  --emit metadata "$unit" -o "$temp/units.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
  "$unit" -o "$temp/libdemand_event_persist.rlib"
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
# observe the real sequelize postgres query generator without opening a database
"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$oracle" /fixture/oracle.cjs \
  --ro-bind "$repo/node_modules" /fixture/node_modules --ro-bind "$repo/yarn.lock" /fixture/yarn.lock \
  --ro-bind "$repo/$model" "/fixture/$model" --ro-bind "$repo/$helper" "/fixture/$helper" \
  --ro-bind "$repo/$migration" "/fixture/$migration" --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/oracle.tsv"
# compare only the exact installed sequelize and pg fixture output
test "$(wc -l < "$temp/oracle.tsv")" -eq 87
printf '%s  %s\n' 6d973df53f62e2f561b35515d1e7da3f0d58b2d9d5a180d8b518b8b2aa4ccb4d "$temp/oracle.tsv" |
  sha256sum --check --status

"${sandbox[@]}" --ro-bind "$temp/units" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay-tests" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" replay-units /fixture/tests --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/oracle.tsv" > "$temp/replay.txt"
grep -Fx 'matched 12 sports title cases, 14 selects, 6 inserts, 3 updates, 2 validation errors and 1 query errors' "$temp/replay.txt"
sha256sum "$temp/oracle.tsv" | cut -d' ' -f1
