#!/usr/bin/bash
# compare the offset-span calculation to the pinned inert node calendar
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
python=/usr/bin/python3.14
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
receipt=.omx/performance/backend/rust-rewrite-20261113/p3/scheduler-calendar-utc-v1.json
pacific=/usr/share/zoneinfo/America/Los_Angeles
utc=/usr/share/zoneinfo/Etc/UTC
base=scheduler_calendar_span
extra=()
# select only a known fixture and keep the default standalone check
if (($# != 0)); then
  if (($# != 1)) || [[ "$1" != "--compose" ]]; then
    printf 'usage: bash %s [--compose]\n' "${BASH_SOURCE[0]}" >&2
    exit 2
  fi
  base=scheduler_model
  extra=(
    --ro-bind "$here/scheduler_slots_oracle.cjs" /fixture/rust/spikes/scheduler_slots_oracle.cjs
    --ro-bind "$repo/server/server.ts" /fixture/server/server.ts
  )
fi
temp="$(mktemp -d /dev/shm/ferry-calendar-span.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  52e0a13e60a981d8c4b6478be2ba5176f69da07948a056bf49cf6f077e30cb41 "$python" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  70b5626a5c9061bbeb7e37d2e1f610ab366f4deaf573ba0426f643a98d8e8ad5 "$repo/$receipt" \
  e1e196dc9a7185adddb33635f28a65a84969fa234b940cdd38315b81d75d1c07 "$here/scheduler_calendar_span_vectors.tsv" \
  2a800de0e1b1c078f731d9422f7a8d0a427a358ab0273b239350914ee5d26ff7 "$repo/server/server.ts" \
  1bbec9021298392a6da86877aa63cee665088faa9f66b0eea057b9e2d1828046 "$repo/server/lib/openaiCameraSchedule.ts" \
  68977bb9ad6d186fefc6c7abd36010a66e30008dcb2d376087a41c49861e7268 "$pacific" \
  8b85846791ab2c8a5463c83a5be3c043e2570d7448434d41398969ed47e3e6f2 "$utc" |
  sha256sum --check --strict --quiet

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
"${clean[@]}" "$python" -I -S -B - "$here/scheduler_calendar_span_tests.rs" "$pacific" "$utc" <<'PY'
from datetime import UTC, datetime
from pathlib import Path
import re
import sys
from zoneinfo import ZoneInfo, _common

source, pacific, utc = map(Path, sys.argv[1:])
test_source = source.read_text(encoding="utf-8")
names = ("START_2026", "SPRING", "FALL", "END_2026")
bounds = {
    name: int(re.search(rf"^const {name}: i64 = ([0-9_]+);$", test_source, re.M)[1])
    for name in names
}
start, spring, fall, end = (bounds[name] for name in names)
assert (start, end) == tuple(
    int(datetime(year, 1, 1, tzinfo=UTC).timestamp()) for year in (2026, 2027)
)
with pacific.open("rb") as stream:
    assert [t for t in _common.load_data(stream)[1] if start <= t < end] == [spring, fall]
    stream.seek(0)
    la = ZoneInfo.from_file(stream)
with utc.open("rb") as stream:
    assert not _common.load_data(stream)[1]
    stream.seek(0)
    z = ZoneInfo.from_file(stream)
for lo, hi, offset, flag in (
    ("START_2026", "SPRING", -28800, False),
    ("SPRING", "FALL", -25200, True),
    ("FALL", "END_2026", -28800, False),
):
    assert f"{lo}..{hi} => ({offset:_}, {hi})" in test_source
    for at in (bounds[lo], bounds[hi] - 1):
        instant = datetime.fromtimestamp(at, tz=UTC)
        assert int(instant.astimezone(la).utcoffset().total_seconds()) == offset
        assert bool(instant.astimezone(la).dst().total_seconds()) == flag
        assert instant.astimezone(z).utcoffset().total_seconds() == 0
print("2026 Pacific transition windows and UTC control match the pinned local TZif")
PY

# admit only the source fixture and the five installed calendar packages
mounts=()
for role in node-schedule long-timeout cron-parser luxon sorted-array-functions; do
  mounts+=(--ro-bind "$repo/node_modules/$role" "/fixture/node_modules/$role")
done
host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
/usr/bin/env -i /usr/bin/timeout 15s /usr/bin/prlimit --fsize=1048576 --core=0 --cpu=8 --nofile=128 -- \
  /usr/bin/setpriv --no-new-privs /usr/bin/bwrap \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 16777216 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --proc /proc --dev /dev --chdir /fixture \
  --ro-bind "$node" "$node" --ro-bind "$repo/$receipt" "/fixture/$receipt" \
  --ro-bind "$here/${base}_oracle.cjs" "/fixture/rust/spikes/${base}_oracle.cjs" \
  "${extra[@]}" \
  "${mounts[@]}" \
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" --setenv PATH /usr/bin:/bin \
  --setenv TZ UTC --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeus -o pipefail -- "rust/spikes/${base}_oracle.cjs" > "$temp/node.tsv" <<'INNER'
# require private namespaces and no application home or secret mounts
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home/ubuntu/.config -a ! -e /home/ubuntu/ferry.fyi -a ! -e /etc -a ! -e /mnt -a ! -e /run
/home/ubuntu/n/bin/node --check "$1"
/home/ubuntu/n/bin/node --max-old-space-size=96 "$1"
INNER
cmp "$temp/node.tsv" "$here/${base}_vectors.tsv"

"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$here/$base.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$here/$base.rs" -o "$temp/tests.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$here/$base.rs" -o "$temp/tests"
"${clean[@]}" "$temp/tests"
sha256sum "$temp/node.tsv" | cut -d' ' -f1
