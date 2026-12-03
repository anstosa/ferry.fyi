#!/usr/bin/bash
# compare fixed no-wrap selectors with the installed converter
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
oracle="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/html-nowrap-document-oracle-v1.cjs"
list_oracle="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/html-nowrap-list-oracle-v1.cjs"
temp="$(mktemp -d /dev/shm/ferry-nowrap-document.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  60eaee1341b88dbd5edd6e21e163a058c737dad3c3da96222a81f1c1e763b340 "$oracle" \
  377ce9b9c0adbafca590870270088917980a2b14050a5c0932e73278e652e539 "$list_oracle" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
src="$here/html_nowrap_document.rs"
replay="$here/html_nowrap_document_replay.rs"
deps=(-L "dependency=$temp" --extern "html_nowrap_layout=$temp/libhtml_nowrap_layout.rlib"
  --extern "html_formatter_home_tree=$temp/libhtml_formatter_home_tree.rlib")
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$here/html_nowrap_layout.rs" \
  "$here/html_formatter_home_tree.rs" "$src" "$replay"
# compile only stand-alone std-only modules without a Cargo graph
for name in html_nowrap_layout html_formatter_home_tree; do
  "${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
    "$here/$name.rs" -o "$temp/lib$name.rlib"
done
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "${deps[@]}" "$src" -o "$temp/units.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "${deps[@]}" "$src" -o "$temp/units"
"${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
  "${deps[@]}" "$src" -o "$temp/libhtml_nowrap_document.rlib"
deps+=(--extern "html_nowrap_document=$temp/libhtml_nowrap_document.rlib")
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  "${deps[@]}" "$replay" -o "$temp/replay.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings -C opt-level=3 \
  "${deps[@]}" "$replay" -o "$temp/replay"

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
# require separate runtime namespaces and no credential mounts
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home -a ! -e /etc -a ! -e /mnt -a ! -e /run
unset HOST_NET HOST_PID
exec "$@"
INNER
)"
# compare each pinned corpus separately with the same bounded rust replay
check_witness() {
  local source="$1" transcript_sha="$2" cases="$3"
  "${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$source" /fixture/oracle.cjs \
    --ro-bind "$repo/node_modules" /fixture/node_modules \
    --ro-bind "$repo/package.json" /fixture/package.json \
    --ro-bind "$repo/yarn.lock" /fixture/yarn.lock --setenv NODE_DISABLE_COMPILE_CACHE 1 \
    -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/node.tsv"
  # compare the complete captured handler and output records before running rust
  printf '%s  %s\n' "$transcript_sha" "$temp/node.tsv" | sha256sum --check --status
  "${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
    -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/node.tsv" > "$temp/replay.txt"
  grep -Fx "matched $cases no-wrap documents in both application modes" "$temp/replay.txt"
}

"${sandbox[@]}" --ro-bind "$temp/units" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
check_witness "$oracle" 8eaebdd88926aeaad66c701f29e009cffd8ae197d8d848abdae2f9908647e810 13
check_witness "$list_oracle" a2ed3f626981eb7a47f2b6f8240a7d92d920cadf30c5669a0145d251676f3c75 16
