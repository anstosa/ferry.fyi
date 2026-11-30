#!/usr/bin/bash
# compare fixed Rust queries against the offline Node reference tree
set -Eeuo pipefail
umask 077
native_model=false
# require explicit native preflight without admitting any real parser input
case "$#:${1-}" in
  0:) ;;
  1:--native-model) native_model=true ;;
  *) printf '%s\n' 'usage: check_html_fixed_selectors.bash [--native-model]' >&2; exit 2 ;;
esac
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
oracle="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/fixed-selector-dom-oracle-v1.cjs"
doctype_probe="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/fixed-selector-doctype-probe-v1.cjs"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
temp="$(mktemp -d /dev/shm/ferry-fixed-selector.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"

printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" |
  sha256sum --check --status

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
sandbox=(
  /usr/bin/env -i /usr/bin/timeout 25s /usr/bin/prlimit --fsize=1048576 --core=0 --cpu=15 --
  /usr/bin/setpriv --no-new-privs /usr/bin/bwrap
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts
  --die-with-parent --new-session --clearenv --size 33554432 --tmpfs /
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin
  --proc /proc --dev /dev --dir /fixture --chdir /fixture
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid"
  --setenv PATH /usr/bin:/bin --setenv LC_ALL C --setenv TZ UTC
)
# check namespaces inside each child before running its exact arguments
check_scope="$(cat <<'SCOPE'
set -euo pipefail
test "$(stat -Lc "%d:%i" /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc "%d:%i" /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq "^CapEff:[[:space:]]+0000000000000000$" /proc/self/status
grep -Eq "^NoNewPrivs:[[:space:]]+1$" /proc/self/status
test ! -e /home -a ! -e /etc -a ! -e /mnt -a ! -e /run
unset HOST_NET HOST_PID
exec "$@"
SCOPE
)"

# run only static fixture literals and an installed parser without application imports
"${sandbox[@]}" \
  --ro-bind "$node" /witness/node \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$repo/package.json" /fixture/package.json \
  --ro-bind "$oracle" /fixture/oracle.cjs \
  --ro-bind "$repo/tests/server/ticket-lookup.test.ts" /fixture/tests/server/ticket-lookup.test.ts \
  --ro-bind "$repo/tests/server/tidal-cancellations.test.ts" /fixture/tests/server/tidal-cancellations.test.ts \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -c "$check_scope" oracle /witness/node --max-old-space-size=256 /fixture/oracle.cjs \
  > "$temp/node.tsv"
printf '%s  %s\n' e82ae4425bcc87039d925b352349cc217e2f94365f86a7e51fe046ad7e5a124d "$temp/node.tsv" |
  sha256sum --check --status

# distinguish a legacy parser quirk from JSDOM's observable doctype-based CSS mode
"${sandbox[@]}" \
  --ro-bind "$node" /witness/node \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$doctype_probe" /fixture/doctype-probe.cjs \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -c "$check_scope" doctype /witness/node --max-old-space-size=128 /fixture/doctype-probe.cjs \
  > "$temp/doctype.jsonl"
printf '%s  %s\n' 48b5bca27ffea004dbcb98a075263ef488503b90ef4dbbfc8c2fa9a8a9fee1b2 "$temp/doctype.jsonl" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C HOME="$temp/home" TMPDIR="$temp")
replay_cfg=(--check-cfg 'cfg(test)' --check-cfg 'cfg(ferry_html5ever_fixture_replay)')
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$here/html_fixed_selectors_replay.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata "${replay_cfg[@]}" \
  "$here/html_fixed_selectors_replay.rs" -o "$temp/test-check.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "${replay_cfg[@]}" \
  "$here/html_fixed_selectors_replay.rs" -o "$temp/tests"
"${sandbox[@]}" --ro-bind "$temp/tests" /witness/tests \
  -- /usr/bin/bash -c "$check_scope" tests /witness/tests
# build the exact selector library separately for the optimized replay
"${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib --crate-name html_fixed_selectors \
  -C opt-level=3 -D warnings "$here/html_fixed_selectors.rs" -o "$temp/libhtml_fixed_selectors.rlib"
"${clean[@]}" "$rust/rustc" --edition 2024 -C opt-level=3 -D warnings "${replay_cfg[@]}" \
  --extern "html_fixed_selectors=$temp/libhtml_fixed_selectors.rlib" \
  "$here/html_fixed_selectors_replay.rs" -o "$temp/replay"
"${sandbox[@]}" --ro-bind "$temp/replay" /witness/replay \
  -- /usr/bin/bash -c "$check_scope" replay /witness/replay < "$temp/node.tsv" > "$temp/replay.txt"
grep -Fx 'ok docs=4 nodes=362 text=174 coalesced=0 q=67 p=13 r=4 x=64' "$temp/replay.txt"
printf 'Node witness SHA-256: '
sha256sum "$temp/node.tsv" | cut -d' ' -f1
printf 'Node doctype controls SHA-256: '
sha256sum "$temp/doctype.jsonl" | cut -d' ' -f1

# the native preflight may compile only the inert interface and must prove rejection
if "$native_model"; then
  model="$here/fixtures/html5ever_interface_model.rs"
  printf '%s  %s\n' \
    0d6d9b750dd35e6b43a84003ecda2c3c4b40c6cd30dc1f305f4eb6b5098e6926 "$model" \
    daa137f3ba5dd9baa237375804cae5c6fb93ef4507c2fc835c0cfe55e33cabe9 "$oracle" |
    sha256sum --check --status
  "${sandbox[@]}" \
    --ro-bind "$node" /witness/node \
    --ro-bind "$repo/node_modules" /fixture/node_modules \
    --ro-bind "$repo/package.json" /fixture/package.json \
    --ro-bind "$oracle" /fixture/oracle.cjs \
    --ro-bind "$repo/tests/server/ticket-lookup.test.ts" /fixture/tests/server/ticket-lookup.test.ts \
    --ro-bind "$repo/tests/server/tidal-cancellations.test.ts" /fixture/tests/server/tidal-cancellations.test.ts \
    --setenv NODE_DISABLE_COMPILE_CACHE 1 \
    -- /usr/bin/bash -c "$check_scope" oracle /witness/node --max-old-space-size=256 \
    /fixture/oracle.cjs --native-input > "$temp/native.tsv"
  # the extension may add source fields only and never change any observations
  awk -F '\t' 'BEGIN { OFS="\t" } $1=="DOC" { print $1,$2,$3; next } { print }' \
    "$temp/native.tsv" > "$temp/projection.tsv"
  cmp "$temp/projection.tsv" "$temp/node.tsv"
  printf '%s  %s\n' 8a08de0a8bdd0df4c88f6a4e75ac3802f67e49ad5ecbe3b99781ee5835c47c77 "$temp/native.tsv" |
    sha256sum --check --status

  model_lib="$temp/libferry_html5ever_api_model.rlib"
  candidate="$temp/libferry_html5ever_wsf_candidate.rlib"
  "${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings \
    --crate-name ferry_html5ever_api_model "$model" -o "$model_lib"
  "${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings \
    --crate-name ferry_html5ever_wsf_candidate --extern "html5ever=$model_lib" \
    "$here/html5ever_wsf_candidate.rs" -o "$candidate"
  native_flags=("${replay_cfg[@]}" --cfg ferry_html5ever_fixture_replay -L "dependency=$temp"
    --extern "ferry_html5ever_wsf_candidate=$candidate")
  "${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
    "${native_flags[@]}" "$here/html_fixed_selectors_replay.rs" -o "$temp/native.rmeta"
  "${clean[@]}" "$rust/rustc" --edition 2024 -C opt-level=3 -D warnings \
    "${native_flags[@]}" "$here/html_fixed_selectors_replay.rs" -o "$temp/native-replay"
  # a legacy header must be rejected before the configured native parser is invoked
  status=0
  "${sandbox[@]}" --ro-bind "$temp/native-replay" /witness/native \
    -- /usr/bin/bash -c "$check_scope" native /witness/native < "$temp/node.tsv" \
    > "$temp/legacy.stdout" 2> "$temp/legacy.stderr" || status=$?
  test "$status" -eq 1
  test ! -s "$temp/legacy.stdout"
  grep -Fx 'fixed-selector replay failed: line 1: wrong field count' "$temp/legacy.stderr"

  # a native header must reach the configured parser and the model must refuse it
  status=0
  "${sandbox[@]}" --ro-bind "$temp/native-replay" /witness/native \
    -- /usr/bin/bash -c "$check_scope" native /witness/native < "$temp/native.tsv" \
    > "$temp/native.stdout" 2> "$temp/native.stderr" || status=$?
  test "$status" -eq 101
  test ! -s "$temp/native.stdout"
  grep -Fx 'compile-only html5ever interface model cannot parse input' "$temp/native.stderr"
  printf 'Native-input witness SHA-256: '
  sha256sum "$temp/native.tsv" | cut -d' ' -f1
fi
