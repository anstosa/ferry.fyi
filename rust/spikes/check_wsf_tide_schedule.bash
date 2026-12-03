#!/usr/bin/bash
# compare rust tide route and slot selection against pinned node
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
oracle="$here/wsf_tide_schedule_oracle.cjs"
calendar="$here/ospi_school_window_offset_fixture.py"
zones=/usr/share/zoneinfo
python=/usr/bin/python3
ts_file=server/lib/wsf/tidalCancellations.ts
schedule=server/lib/wsf/updateSchedules.ts
temp="$(mktemp -d /dev/shm/ferry-wsf-schedule.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  f4f396431edb8e811233ab95a47e591a5e50cfe3f18d0a1e35888dba3faf8112 "$repo/$ts_file" \
  52e0a13e60a981d8c4b6478be2ba5176f69da07948a056bf49cf6f077e30cb41 "$python" \
  68977bb9ad6d186fefc6c7abd36010a66e30008dcb2d376087a41c49861e7268 "$zones/America/Los_Angeles" \
  e9ed07d7bee0c76a9d442d091ef1f01668fee7c4f26014c0a868b19fe6c18a95 "$zones/America/New_York" \
  8589353a8cfe2e3d4fb9909b355d96248bce2ed0b04b0ab6bbaddc6f567edcd4 "$zones/Pacific/Kiritimati" \
  1ad117b6397045681ea7ff840693020869d6b6d299fea0fefd91edcfa6bd1c08 "$calendar" \
  c25279bb19da24e5bceb540f963bd1b371aa6783b0aa64e7f84431ed535479e2 "$repo/$schedule" \
  89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca "$repo/node_modules/luxon/build/node/luxon.js" \
  569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39 "$repo/node_modules/typescript/lib/typescript.js" \
  5c91402ea655bf4a2fb10957e2226150d03d0cf133681e1e5fca0b2899fe587d "$oracle" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
deps=(-L "dependency=$temp")
source="$here/wsf_tide_schedule.rs"
replay="$here/wsf_tide_schedule_replay.rs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$source" "$replay"
# compile the existing civil-time kernel with the new selection component
for name in html_text_stack html_formatter_home_tree html_nowrap_layout html_native_lexer \
  html_ingress_utf8 html_formatter_postlexical html_nowrap_document html_native_formatter \
  ospi_school_breaks ospi_school_job ospi_school_window \
  wsf_tide_schedule; do
  "${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
    "${deps[@]}" "$here/$name.rs" -o "$temp/lib$name.rlib"
  deps+=(--extern "$name=$temp/lib$name.rlib")
done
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
  --ro-bind "$repo/node_modules/typescript" /fixture/node_modules/typescript \
  --ro-bind "$repo/node_modules/luxon" /fixture/node_modules/luxon \
  --ro-bind "$repo/$ts_file" "/fixture/$ts_file" \
  --ro-bind "$repo/$schedule" "/fixture/$schedule" \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/node.tsv"
# require the full pinned reference transcript before replay
test "$(wc -l < "$temp/node.tsv")" -eq 111
test "$(wc -c < "$temp/node.tsv")" -eq 2105
printf '%s  %s\n' b5b073a05e563ae1204f1e645507d88a8962be8b1db60bd6ac318f282383d37f "$temp/node.tsv" |
  sha256sum --check --status

"${sandbox[@]}" --ro-bind "$temp/units" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay-tests" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" replay-tests /fixture/tests --test-threads=1
# provide independent zone intervals followed by the exact schedule cases
{
  cat "$temp/offsets.tsv"
  printf 'CASES\n'
  cat "$temp/node.tsv"
} > "$temp/combined.tsv"
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/combined.tsv" > "$temp/replay.txt"
grep -Fx 'matched 9 WSF tide service filters, 6 fetches, 9 kept sailings, 7 merge plans, 10 input slots, 13 output slots and 13 cancellations' "$temp/replay.txt"
sha256sum "$temp/node.tsv" | cut -d' ' -f1
