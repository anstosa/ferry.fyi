#!/usr/bin/bash
# type-check native callbacks against an inert interface model, not the real parser
set -Eeuo pipefail
umask 077
test "$#" -eq 0
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
node=/home/ubuntu/n/bin/node
source="$here/html5ever_wsf_candidate.rs"
model="$here/fixtures/html5ever_interface_model.rs"
real_tests="$here/fixtures/html5ever_real_link_tests.rs"
oracle="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/html5ever-native-smoke-node-v1.cjs"
temp="$(mktemp -d /dev/shm/ferry-html5ever-callbacks.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  0d6d9b750dd35e6b43a84003ecda2c3c4b40c6cd30dc1f305f4eb6b5098e6926 "$model" \
  951f6a49b027e08617cf876d1a80cd2acd767e1767e1597986168763074c31b9 "$oracle" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
model_lib="$temp/libferry_html5ever_api_model.rlib"
adapter_lib="$temp/libferry_html5ever_wsf_candidate.rlib"
flags=(--edition 2024 -D warnings)
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$model" "$source" "$real_tests"
"${clean[@]}" "$rust/clippy-driver" "${flags[@]}" --crate-type rlib --emit metadata \
  "$model" -o "$temp/model.rmeta"
"${clean[@]}" "$rust/rustc" "${flags[@]}" --crate-type rlib --crate-name ferry_html5ever_api_model \
  "$model" -o "$model_lib"
"${clean[@]}" "$rust/clippy-driver" "${flags[@]}" --test --emit metadata \
  --extern "html5ever=$model_lib" "$source" -o "$temp/callbacks.rmeta"
"${clean[@]}" "$rust/rustc" "${flags[@]}" --test -C opt-level=3 \
  --extern "html5ever=$model_lib" "$source" -o "$temp/callbacks"
"${clean[@]}" "$rust/rustc" "${flags[@]}" --crate-type rlib --crate-name ferry_html5ever_wsf_candidate \
  --extern "html5ever=$model_lib" "$source" -o "$adapter_lib"
"${clean[@]}" "$rust/clippy-driver" "${flags[@]}" --test --emit metadata -L "dependency=$temp" \
  --extern "ferry_html5ever_wsf_candidate=$adapter_lib" "$real_tests" -o "$temp/held.rmeta"
"${clean[@]}" "$rust/rustc" "${flags[@]}" --test -L "dependency=$temp" \
  --extern "ferry_html5ever_wsf_candidate=$adapter_lib" "$real_tests" -o "$temp/held"

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
sandbox=(/usr/bin/env -i /usr/bin/timeout 20s /usr/bin/prlimit --fsize=131072 --core=0 --cpu=10 --nofile=128 --
  /usr/bin/setpriv --no-new-privs /usr/bin/bwrap
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts
  --die-with-parent --new-session --clearenv --size 16777216 --tmpfs /
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin
  --proc /proc --dev /dev --dir /fixture --chdir /fixture
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" --setenv PATH /usr/bin:/bin
  --setenv TZ UTC --setenv LC_ALL C)
scope="$(cat <<'INNER'
# prove the expected isolation before running the callback witness
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home -a ! -e /etc -a ! -e /mnt -a ! -e /run
unset HOST_NET HOST_PID
exec "$@"
INNER
)"
"${sandbox[@]}" --ro-bind "$temp/callbacks" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" callback-tests /fixture/tests --test-threads=1

# deliberately prove one real-only test cannot succeed when linked to the model
status=0
"${sandbox[@]}" --ro-bind "$temp/held" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" model-refusal /fixture/tests \
  --exact native_parse_preserves_the_source_specific_bom_boundary > "$temp/refusal.txt" 2>&1 || status=$?
test "$status" -eq 101
grep -Fx 'compile-only html5ever interface model cannot parse input' "$temp/refusal.txt"
grep -Fq '1 failed' "$temp/refusal.txt"
# verify the pinned node predictions for the held native integration cases
"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$oracle" /fixture/oracle.cjs \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$repo/package.json" /fixture/package.json \
  --ro-bind "$real_tests" /fixture/rust/spikes/fixtures/html5ever_real_link_tests.rs \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" node-oracle /witness/node --max-old-space-size=192 /fixture/oracle.cjs \
  > "$temp/node.jsonl"
test "$(wc -l < "$temp/node.jsonl")" -eq 5
printf '%s  %s\n' 5f8b1a0df3f8ac68e6f1fb29103e5381a90f5dc76200aa7807933b2d7b50c614 "$temp/node.jsonl" |
  sha256sum --check --status
printf '5 pinned Node reference rows; transcript SHA-256: '
sha256sum "$temp/node.jsonl" | cut -d' ' -f1
printf '%s\n' 'callback model verified; actual html5ever linkage and parser tests remain held'
