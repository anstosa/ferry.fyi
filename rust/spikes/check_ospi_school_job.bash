#!/usr/bin/bash
# compare ordered rust school break intents with the installed typescript updater
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
oracle="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/ospi-school-job-oracle-v1.cjs"
calendar="$here/ospi_school_job_zone_fixture.py"
zoneinfo=/usr/share/zoneinfo/America/Los_Angeles
python=/usr/bin/python3
ts_file=server/lib/demandEvents/updateSchoolBreakEvents.ts
temp="$(mktemp -d /dev/shm/ferry-ospi-job.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  e370215a3fd449b7347de48279a8053d152121f04faf5e9aa85d7cef851f4819 "$repo/$ts_file" \
  52e0a13e60a981d8c4b6478be2ba5176f69da07948a056bf49cf6f077e30cb41 "$python" \
  68977bb9ad6d186fefc6c7abd36010a66e30008dcb2d376087a41c49861e7268 "$zoneinfo" \
  979569c56b34dc4306aa3e26eb44dd4af62885943d175401153b86743d9c6a09 "$calendar" \
  4555757e70d037b322d811eb66656d267d554539d2c13777b5d75ae29c2bb03c "$oracle" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
deps=(-L "dependency=$temp")
source="$here/ospi_school_job.rs"
replay="$here/ospi_school_job_replay.rs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$source" "$replay"
# compile the already validated parser stages and the sequential intent machine
for name in html_text_stack html_formatter_home_tree html_nowrap_layout html_native_lexer \
  html_ingress_utf8 html_formatter_postlexical html_nowrap_document html_native_formatter ospi_school_breaks ospi_school_job; do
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
# generate the independent named-zone day bounds without using node or ambient tz
"${sandbox[@]}" --ro-bind "$calendar" /fixture/calendar.py --ro-bind "$zoneinfo" /fixture/Los_Angeles \
  -- /usr/bin/bash -Eeuc "$scope" calendar "$python" -I -B -S /fixture/calendar.py /fixture/Los_Angeles > "$temp/days.tsv"
test "$(wc -l < "$temp/days.tsv")" -eq 6575
printf '%s  %s\n' 3fdde59123f738bf98999f20d6563df9f69e07d2d8d7d21d647c6decb9661881 "$temp/days.tsv" |
  sha256sum --check --status

"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$oracle" /fixture/oracle.cjs \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$repo/$ts_file" "/fixture/$ts_file" \
  --ro-bind "$repo/package.json" /fixture/package.json \
  --ro-bind "$repo/yarn.lock" /fixture/yarn.lock --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/node.tsv"
# require the exact node effect and output transcript
printf '%s  %s\n' cbfafbb11c2cad29cdd9bf1b4af3d074d77eff7b864fe67d418cf39b461dfc07 "$temp/node.tsv" |
  sha256sum --check --status

"${sandbox[@]}" --ro-bind "$temp/units" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
# provide independent calendar and typescript action records as one bounded stream
{
  cat "$temp/days.tsv"
  printf 'CASES\n'
  cat "$temp/node.tsv"
} > "$temp/combined.tsv"
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/combined.tsv" > "$temp/replay.txt"
grep -Fx 'matched 14 OSPI school jobs, 46 effects and 6 event rows' "$temp/replay.txt"
