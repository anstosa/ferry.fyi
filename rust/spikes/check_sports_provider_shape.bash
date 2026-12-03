#!/usr/bin/bash
# compare rust provider shape traversal with the current typescript
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
oracle="$here/sports_provider_shape_oracle.cjs"
calendar="$here/ospi_school_window_offset_fixture.py"
zones=/usr/share/zoneinfo
python=/usr/bin/python3
ts_file=server/lib/demandEvents/updateMajorSportsEvents.ts
temp="$(mktemp -d /dev/shm/ferry-sports-shape.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  c1c6b6f303ae730ca10fe6287a0943e1ba6ff900d6e0d171538798dbc6dc14c7 "$repo/$ts_file" \
  52e0a13e60a981d8c4b6478be2ba5176f69da07948a056bf49cf6f077e30cb41 "$python" \
  68977bb9ad6d186fefc6c7abd36010a66e30008dcb2d376087a41c49861e7268 "$zones/America/Los_Angeles" \
  e9ed07d7bee0c76a9d442d091ef1f01668fee7c4f26014c0a868b19fe6c18a95 "$zones/America/New_York" \
  8589353a8cfe2e3d4fb9909b355d96248bce2ed0b04b0ab6bbaddc6f567edcd4 "$zones/Pacific/Kiritimati" \
  1ad117b6397045681ea7ff840693020869d6b6d299fea0fefd91edcfa6bd1c08 "$calendar" \
  d79f908f03f97c1f577fc35dd57954a883dc8afb804e0db474181713fcb626bc "$oracle" \
  ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8 "$here/js_number_text.rs" \
  c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a "$here/js_json_text.rs" \
  b9965cdc721c399279d308ccccb5d6f39c6827e23754e47d0b89960e7f3434e8 "$here/sports_schedule.rs" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
deps=(-L "dependency=$temp")
source="$here/sports_provider_shape.rs"
replay="$here/sports_provider_shape_replay.rs"
compound="$here/js_json_text.rs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$source" "$replay" "$compound"
# compile the shared civil planner and the tested sports coordinator
for name in html_text_stack html_formatter_home_tree html_nowrap_layout html_native_lexer \
  html_ingress_utf8 html_formatter_postlexical html_nowrap_document html_native_formatter \
  ospi_school_breaks ospi_school_job ospi_school_window demand_event_persist sports_schedule js_number_text js_json_text sports_provider_iso sports_provider_shape; do
  "${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
    "${deps[@]}" "$here/$name.rs" -o "$temp/lib$name.rlib"
  deps+=(--extern "$name=$temp/lib$name.rlib")
done
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "${deps[@]}" "$compound" -o "$temp/compound-tests.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "${deps[@]}" "$compound" -o "$temp/compound-tests"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "${deps[@]}" "$source" -o "$temp/units.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "${deps[@]}" "$source" -o "$temp/units"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "${deps[@]}" "$replay" -o "$temp/replay-tests.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "${deps[@]}" "$replay" -o "$temp/replay-tests"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  "${deps[@]}" "$replay" -o "$temp/replay.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings -C opt-level=3 \
  "${deps[@]}" "$replay" -o "$temp/replay"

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
# generate independent system offsets from only the three bound named-zone files
"${sandbox[@]}" --ro-bind "$calendar" /fixture/calendar.py \
  --ro-bind "$zones/America/Los_Angeles" /fixture/zones/America/Los_Angeles \
  --ro-bind "$zones/America/New_York" /fixture/zones/America/New_York \
  --ro-bind "$zones/Pacific/Kiritimati" /fixture/zones/Pacific/Kiritimati \
  -- /usr/bin/bash -Eeuc "$scope" calendar "$python" -I -B -S /fixture/calendar.py /fixture/zones > "$temp/offsets.tsv"
test "$(wc -l < "$temp/offsets.tsv")" -eq 289
printf '%s  %s\n' 6a732f79b7183f6780b282fc40ca52591ea0ba62cdbd01b3a06c323d6f2fdd08 "$temp/offsets.tsv" |
  sha256sum --check --status

"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$oracle" /fixture/oracle.cjs \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$repo/$ts_file" "/fixture/$ts_file" \
  --ro-bind "$repo/package.json" /fixture/package.json \
  --ro-bind "$repo/yarn.lock" /fixture/yarn.lock --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/node.tsv"
# require the exact decoded trees and independently observed provider effects
test "$(wc -l < "$temp/node.tsv")" -eq 1146
test "$(head -n 789 "$temp/node.tsv" | sha256sum | cut -d' ' -f1)" = \
  81fe35f89e9d435deb1ecc9ae3e7764d8d6deef00f67cd33c3ce18f80d4c2ac9
printf '%s  %s\n' 255d179247ff2b3177cf7326b423de2404aa6f86518cc0836e050bf9d61910ad "$temp/node.tsv" |
  sha256sum --check --status

"${sandbox[@]}" --ro-bind "$temp/units" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/compound-tests" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" compound-tests /fixture/tests --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay-tests" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" replay-tests /fixture/tests --test-threads=1
# provide independent zone intervals followed by the exact provider shape cases
{
  cat "$temp/offsets.tsv"
  printf 'CASES\n'
  cat "$temp/node.tsv"
} > "$temp/combined.tsv"
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/combined.tsv" > "$temp/replay.txt"
grep -Fx 'matched 44 sports shape cases, 585 nodes, 24 rows, 9 warnings and 12 failures' "$temp/replay.txt"
sha256sum "$temp/node.tsv" | cut -d' ' -f1
