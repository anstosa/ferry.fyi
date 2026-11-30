#!/usr/bin/bash
# compare inert scheduler order against the pinned local node fixture
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
temp="$(mktemp -d /dev/shm/ferry-scheduler-slots.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" |
  sha256sum --check --status

# expose only the witness, its source inputs and six static package trees
mounts=()
for role in typescript node-schedule long-timeout cron-parser luxon sorted-array-functions; do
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
  --ro-bind "$node" "$node" \
  --ro-bind "$repo/server/server.ts" /fixture/server/server.ts \
  --ro-bind "$repo/server/lib/openaiCameraSchedule.ts" /fixture/server/lib/openaiCameraSchedule.ts \
  --ro-bind "$here/scheduler_slots_oracle.cjs" /fixture/rust/spikes/scheduler_slots_oracle.cjs \
  "${mounts[@]}" \
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" --setenv PATH /usr/bin:/bin \
  --setenv TZ UTC --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeus -o pipefail > "$temp/node.tsv" <<'INNER'
# refuse ambient host namespaces or access to application credentials
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home/ubuntu/.config -a ! -e /home/ubuntu/ferry.fyi -a ! -e /etc -a ! -e /mnt -a ! -e /run
/home/ubuntu/n/bin/node --check rust/spikes/scheduler_slots_oracle.cjs
/home/ubuntu/n/bin/node --max-old-space-size=128 rust/spikes/scheduler_slots_oracle.cjs
INNER
cmp "$temp/node.tsv" "$here/scheduler_slots_vectors.tsv"

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$here/scheduler_slots.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$here/scheduler_slots.rs" -o "$temp/tests.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$here/scheduler_slots.rs" -o "$temp/tests"
"${clean[@]}" "$temp/tests"
sha256sum "$temp/node.tsv" | cut -d' ' -f1
