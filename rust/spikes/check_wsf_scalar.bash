#!/usr/bin/bash
# compare rust number and wsf scalar semantics with pinned node
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
node=/home/ubuntu/n/bin/node
repo="$(cd -- "$here/../.." && pwd -P)"
tide_source="$repo/server/lib/wsf/tidalCancellations.ts"
oracle="$here/wsf_scalar_oracle.cjs"
temp="$(mktemp -d /dev/shm/ferry-wsf-scalar.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  f4f396431edb8e811233ab95a47e591a5e50cfe3f18d0a1e35888dba3faf8112 "$tide_source" \
  5c92043ed21bff4b9a52df94be9acbecf730dbc29fe012b840aaa0fff391e598 "$oracle" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
number=(--extern "js_string_number=$temp/libjs_string_number.rlib")
replay=(-L "dependency=$temp" "${number[@]}" --extern "wsf_tide_scalar=$temp/libwsf_tide_scalar.rlib")
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check \
  "$here/js_string_number.rs" "$here/wsf_tide_scalar.rs" "$here/wsf_scalar_replay.rs"
"${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
  "$here/js_string_number.rs" -o "$temp/libjs_string_number.rlib"
"${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
  "${number[@]}" "$here/wsf_tide_scalar.rs" -o "$temp/libwsf_tide_scalar.rlib"
# exercise the local units before using either module as a witness candidate
for name in js_string_number wsf_tide_scalar wsf_scalar_replay; do
  args=()
  # supply only the dependencies used by this root
  case "$name" in
    wsf_tide_scalar) args=("${number[@]}") ;;
    wsf_scalar_replay) args=("${replay[@]}") ;;
  esac
  "${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings \
    "${args[@]}" --emit metadata "$here/$name.rs" -o "$temp/$name.rmeta"
  "${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
    "${args[@]}" "$here/$name.rs" -o "$temp/$name"
done
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings -C opt-level=3 \
  "${replay[@]}" "$here/wsf_scalar_replay.rs" -o "$temp/replay"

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
# load only pinned node and the exact local tidal source
"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$oracle" /fixture/oracle.cjs \
  --ro-bind "$tide_source" /fixture/server/lib/wsf/tidalCancellations.ts \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/oracle.tsv"
# require the complete pinned transcript before running the candidate
test "$(wc -l < "$temp/oracle.tsv")" -eq 1126
test "$(wc -c < "$temp/oracle.tsv")" -eq 289139
printf '%s  %s\n' 9acd186b8be7364453a7a31af137473f570259e2620b81b68bf6c2e1aff25d27 "$temp/oracle.tsv" |
  sha256sum --check --status
# isolate every local test and the reference replay
for name in js_string_number wsf_tide_scalar wsf_scalar_replay; do
  "${sandbox[@]}" --ro-bind "$temp/$name" /fixture/tests \
    -- /usr/bin/bash -Eeuc "$scope" "$name" /fixture/tests --test-threads=1
done
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/oracle.tsv" > "$temp/replay.txt"
grep -Fx 'matched 1051 JS string numbers (227 NaN) and 75 WSF tidal scalar cases' "$temp/replay.txt"
sha256sum "$temp/oracle.tsv" | cut -d' ' -f1
