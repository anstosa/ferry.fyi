#!/usr/bin/bash
# compare the composed discovery, resolver and published-set lifetimes offline
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
middleware=node_modules/express-oauth2-jwt-bearer
remote="$middleware/node_modules/jose/dist/node/cjs/jwks/remote.js"
temp="$(mktemp -d /dev/shm/ferry-jwks-outer.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
mkdir "$temp/home"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" |
  sha256sum --check --status

clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC HOME="$temp/home" TMPDIR="$temp")
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$here/auth0_cache_layers.rs" "$here/jwks_outer_replay.rs"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$here/auth0_cache_layers.rs" -o "$temp/unit"
"${clean[@]}" "$temp/unit"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  "$here/jwks_outer_replay.rs" -o "$temp/replay.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings "$here/jwks_outer_replay.rs" -o "$temp/replay"
"${clean[@]}" "$temp/replay" > "$temp/rust.tsv"

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
/usr/bin/env -i /usr/bin/timeout 15s /usr/bin/prlimit --fsize=1048576 --core=0 --cpu=8 --nofile=128 -- \
  /usr/bin/setpriv --no-new-privs /usr/bin/bwrap \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 16777216 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --proc /proc --dev /dev --chdir /fixture \
  --ro-bind "$node" "$node" \
  --ro-bind "$repo/$middleware/dist/index.js" "/fixture/$middleware/dist/index.js" \
  --ro-bind "$repo/$remote" "/fixture/$remote" \
  --ro-bind "$here/jwks_outer_cases.txt" /fixture/rust/spikes/jwks_outer_cases.txt \
  --ro-bind "$here/jwks_outer_oracle.cjs" /fixture/rust/spikes/jwks_outer_oracle.cjs \
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" --setenv PATH /usr/bin:/bin \
  --setenv TZ UTC --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- /usr/bin/bash -Eeus -o pipefail > "$temp/node.tsv" <<'INNER'
# require isolated namespaces and no ambient application home or credentials
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home/ubuntu/.config -a ! -e /home/ubuntu/ferry.fyi -a ! -e /etc -a ! -e /mnt -a ! -e /run
/home/ubuntu/n/bin/node --check rust/spikes/jwks_outer_oracle.cjs
/home/ubuntu/n/bin/node --max-old-space-size=96 \
  rust/spikes/jwks_outer_oracle.cjs rust/spikes/jwks_outer_cases.txt
INNER
cmp "$temp/node.tsv" "$temp/rust.tsv"
awk -F '\t' '($2 == 1) { cases++ } $5 != "-" { completed += split($5, ids, ",") }
  $3 != "-" { meta += split($3, modes, ",") } $4 != "-" { keys += split($4, loads, ",") }
  END { printf "%d scenarios, %d matching transitions, %d completed lookups; %d discovery and %d key starts\n",
    cases, NR, completed, meta, keys }' "$temp/node.tsv"
sha256sum "$temp/node.tsv" | cut -d' ' -f1
