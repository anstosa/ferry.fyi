#!/usr/bin/bash
# compare raw rust lexer events and output with the installed converter
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
oracle="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/html-native-lexer-oracle-v1.cjs"
unicode_generator="$here/generate_html_lexer_unicode.cjs"
temp="$(mktemp -d /dev/shm/ferry-html-native-lexer.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  d3cc5e92b74fcf8d17b7366638fe9086991d910a41abdca1f110efd23410d8a4 "$unicode_generator" \
  fb4103f01b9b7bf2e52bd1b34ccab506d353a204db57d91f1d9210a6e4bc0b0e "$here/html_lexer_unicode.rs" \
  e7a93b009565cfce55919a381437ac4db883e9da2126fa28b91d12732bc53d96 "$here/html_lexer_unicode_LICENSE.txt" \
  2587b848870187e575cfca226611e8001e2ca4f7562b1843dd06a1e74c2f68d5 "$oracle" | sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
deps=(-L "dependency=$temp")
lexer="$here/html_native_lexer.rs"
formatter="$here/html_native_formatter.rs"
replay="$here/html_native_lexer_replay.rs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$lexer" "$formatter" "$replay"
# compile the existing bounded stages in dependency order without cargo
for name in html_text_stack html_formatter_home_tree html_nowrap_layout html_native_lexer \
  html_formatter_postlexical html_nowrap_document html_native_formatter; do
  "${clean[@]}" "$rust/rustc" --edition 2024 --crate-type rlib -D warnings -C opt-level=3 \
    "${deps[@]}" "$here/$name.rs" -o "$temp/lib$name.rlib"
  deps+=(--extern "$name=$temp/lib$name.rlib")
done
# lint the new code with test and replay paths enabled
for name in html_native_lexer html_native_formatter; do
  "${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
    "${deps[@]}" "$here/$name.rs" -o "$temp/$name.rmeta"
  "${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
    "${deps[@]}" "$here/$name.rs" -o "$temp/$name-tests"
done
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  "${deps[@]}" "$replay" -o "$temp/replay.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings -C opt-level=3 \
  "${deps[@]}" "$replay" -o "$temp/replay"

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
sandbox=(/usr/bin/env -i /usr/bin/timeout 20s /usr/bin/prlimit --fsize=196608 --core=0 --cpu=10 --nofile=128 --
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
# regenerate only the pinned contextual properties without mounting app dependencies
"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$unicode_generator" /fixture/unicode.cjs \
  -- /usr/bin/bash -Eeuc "$scope" unicode /witness/node --max-old-space-size=64 /fixture/unicode.cjs > "$temp/unicode.rs"
cmp "$temp/unicode.rs" "$here/html_lexer_unicode.rs"

"${sandbox[@]}" --ro-bind "$node" /witness/node --ro-bind "$oracle" /fixture/oracle.cjs \
  --ro-bind "$repo/node_modules" /fixture/node_modules \
  --ro-bind "$repo/package.json" /fixture/package.json \
  --ro-bind "$repo/yarn.lock" /fixture/yarn.lock --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 /fixture/oracle.cjs > "$temp/node.tsv"
# reject any changes to the complete raw input, lexical and text oracle
printf '%s  %s\n' e3c7287e4aae0a19784e2d802ac209c7f9421ab5dec74d91e8e1b665259ba16c "$temp/node.tsv" |
  sha256sum --check --status

for name in html_native_lexer html_native_formatter; do
  "${sandbox[@]}" --ro-bind "$temp/$name-tests" /fixture/tests \
    -- /usr/bin/bash -Eeuc "$scope" units /fixture/tests --test-threads=1
done
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/node.tsv" > "$temp/replay.txt"
grep -Fx 'matched 22 raw html documents, 222 lexical events and 1 marker errors' "$temp/replay.txt"
