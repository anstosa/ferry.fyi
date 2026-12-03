#!/usr/bin/bash
# compare composed offline tidal cache and schedule refresh traces
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
tide="$repo/server/lib/wsf/tidalCancellations.ts"
schedule="$repo/server/lib/wsf/updateSchedules.ts"
oracle="$here/wsf_tide_flow_oracle.cjs"
temp="$(mktemp -d /dev/shm/ferry-wsf-flow.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  f4f396431edb8e811233ab95a47e591a5e50cfe3f18d0a1e35888dba3faf8112 "$tide" \
  c25279bb19da24e5bceb540f963bd1b371aa6783b0aa64e7f84431ed535479e2 "$schedule" \
  bcf577e0fe48db5b9b6a917228f8be8e62d83696b87eb6711d705d28772adba7 "$repo/node_modules/jsdom/lib/api.js" \
  89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca "$repo/node_modules/luxon/build/node/luxon.js" \
  569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39 "$repo/node_modules/typescript/lib/typescript.js" \
  c9a3c93cf3b5da58abfcadf051d8ee5745b946467f23ec6b6e7e0a3ce24a3afb "$oracle" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
deps=(-L "dependency=$temp")
flow="$here/wsf_tide_flow.rs"
witness="$here/wsf_tide_flow_witness.rs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$flow" "$witness"
# compile existing components without resolving cargo sources
for name in html_text_stack html_formatter_home_tree html_nowrap_layout html_native_lexer \
  html_ingress_utf8 html_formatter_postlexical html_nowrap_document html_native_formatter \
  ospi_school_breaks ospi_school_job ospi_school_window html_fixed_selectors \
  js_string_number wsf_tide_scalar wsf_tide_projection wsf_tide_cache wsf_tide_schedule wsf_tide_slot wsf_tide_flow; do
  "${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
    "${deps[@]}" "$here/$name.rs" -o "$temp/lib$name.rlib"
  deps+=(--extern "$name=$temp/lib$name.rlib")
done
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "${deps[@]}" "$flow" -o "$temp/unit.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "${deps[@]}" "$flow" -o "$temp/units"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  "${deps[@]}" "$witness" -o "$temp/witness.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings -C opt-level=3 \
  "${deps[@]}" "$witness" -o "$temp/witness"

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
# require isolated namespaces and no ambient app configuration
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home -a ! -e /etc -a ! -e /mnt -a ! -e /run
unset HOST_NET HOST_PID
exec "$@"
INNER
)"
# execute the pinned reference with inert effects and an actual response body
"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$oracle" /fixture/oracle.cjs \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$tide" /fixture/server/lib/wsf/tidalCancellations.ts \
  --ro-bind "$schedule" /fixture/server/lib/wsf/updateSchedules.ts \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/node.tsv"
# require the complete reviewed reference rather than accepting two empty traces
test "$(wc -l < "$temp/node.tsv")" -eq 7
test "$(wc -c < "$temp/node.tsv")" -eq 158
printf '%s  %s\n' 5f8e86b318c628502e7b1f34c941a9dfd075a6b30c27e404f201f4fba6539f11 "$temp/node.tsv" |
  sha256sum --check --status

"${sandbox[@]}" --ro-bind "$temp/units" /fixture/tests \
  -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
# the rust program derives its trace without taking any reference output as input
"${sandbox[@]}" --ro-bind "$temp/witness" /fixture/witness \
  -- /usr/bin/bash -Eeuc "$scope" witness /fixture/witness > "$temp/rust.tsv"
cmp "$temp/node.tsv" "$temp/rust.tsv"
cat "$temp/rust.tsv"
sha256sum "$temp/node.tsv" | cut -d' ' -f1
