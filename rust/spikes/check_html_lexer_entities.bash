#!/usr/bin/bash
# compare the dependency-free rust decoder with the exact installed htmlparser2 entity decoder
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
entities="$repo/node_modules/htmlparser2/node_modules/entities"
temp="$(mktemp -d /dev/shm/ferry-html-entities.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  14fe5351b984b107b25774a140fdf2da00385e6ab5a7671df13357c6a0fbfb33 \
    "$here/generate_html_lexer_entities_data.cjs" \
  6f3e31d789d91d8ac299b5a118990bbaaf0666e83bd2381b3d69756ea04c8e72 \
    "$here/html_lexer_entities_oracle.cjs" \
  c3200b73383ea3d1dea17594f714d6d6862ddd9a32c325c3d738ab52bee5cd2a \
    "$here/html_lexer_entities_data.bin" \
  cb992345949ccd6e8394b2cd6c465f7b897c864f845937dbf64e8997f389e164 \
    "$here/html_lexer_entities_LICENSE.txt" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
source="$here/html_lexer_entities.rs"
tests="$here/html_lexer_entities_tests.rs"
data_decl="$here/html_lexer_entities_data.rs"
replay="$here/html_lexer_entities_replay.rs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$source" "$tests" "$data_decl" "$replay"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$source" -o "$temp/unit.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$source" -o "$temp/unit"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  "$replay" -o "$temp/replay.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 -C opt-level=3 -D warnings \
  "$replay" -o "$temp/replay"

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
sandbox=(/usr/bin/env -i /usr/bin/timeout 30s /usr/bin/prlimit
  --fsize=8388608 --core=0 --cpu=20 --nofile=128 --
  /usr/bin/setpriv --no-new-privs /usr/bin/bwrap
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts
  --die-with-parent --new-session --clearenv --size 33554432 --tmpfs /
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin
  --proc /proc --dev /dev --chdir /fixture
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" --setenv PATH /usr/bin:/bin
  --setenv TZ UTC --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1)
scope="$(cat <<'INNER'
# require isolated namespaces and no ambient home credentials before each witness
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home -a ! -e /etc -a ! -e /mnt -a ! -e /run
exec "$@"
INNER
)"

"${sandbox[@]}" --ro-bind "$node" /witness/node \
  --ro-bind "$entities" /fixture/entities \
  --ro-bind "$here/generate_html_lexer_entities_data.cjs" /fixture/generator.cjs \
  -- /usr/bin/bash -Eeuc "$scope" generator /witness/node --max-old-space-size=96 \
    /fixture/generator.cjs /fixture/entities > "$temp/generated.bin"
cmp "$temp/generated.bin" "$here/html_lexer_entities_data.bin"

"${sandbox[@]}" --ro-bind "$node" /witness/node \
  --ro-bind "$entities" /fixture/entities \
  --ro-bind "$here/html_lexer_entities_oracle.cjs" /fixture/oracle.cjs \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --check /fixture/oracle.cjs
"${sandbox[@]}" --ro-bind "$node" /witness/node \
  --ro-bind "$entities" /fixture/entities \
  --ro-bind "$here/html_lexer_entities_oracle.cjs" /fixture/oracle.cjs \
  -- /usr/bin/bash -Eeuc "$scope" oracle /witness/node --max-old-space-size=128 \
    /fixture/oracle.cjs /fixture/entities/dist/commonjs > "$temp/node.tsv"

# pin the corpus so omitted trie paths or boundary cases cannot silently pass
test "$(wc -l < "$temp/node.tsv")" -eq 196726
printf '%s  %s\n' d0e7b2be1f870495ac7bf6ecbae88eee0ebe35322d1862e4c79ba988af7b36b6 \
  "$temp/node.tsv" | sha256sum --check --status
"${sandbox[@]}" --ro-bind "$temp/unit" /fixture/unit \
  -- /usr/bin/bash -Eeuc "$scope" unit /fixture/unit --test-threads=1
"${sandbox[@]}" --ro-bind "$temp/replay" /fixture/replay \
  -- /usr/bin/bash -Eeuc "$scope" replay /fixture/replay < "$temp/node.tsv"

printf '%d differential cases across %d unique inputs; corpus sha256 %s\n' \
  "$(wc -l < "$temp/node.tsv")" "$(( $(wc -l < "$temp/node.tsv") / 2 ))" \
  "$(sha256sum "$temp/node.tsv" | cut -d' ' -f1)"
