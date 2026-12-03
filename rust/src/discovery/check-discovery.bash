#!/usr/bin/bash
# check discovery documents without cargo or a database
set -Eeuo pipefail
test "$#" -eq 0
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
bwrap=/usr/bin/bwrap
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" |
  sha256sum --check --status
temp="$(mktemp -d /dev/shm/ferry-robots.XXXXXXXX)"
# remove only this run's fixed generated files
trap 'find "$temp" -depth -delete' EXIT
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TMPDIR="$temp" NODE_DISABLE_COMPILE_CACHE=1)
"${clean[@]}" "$node" "$here/generate-robots.cjs" --check
"${clean[@]}" "$node" "$here/generate-assetlinks.cjs" --check
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$here/robots_oracle.rs"
cat > "$temp/discovery-root.rs" <<EOF
#![forbid(unsafe_code)]
#[path = "$here/../http/cache.rs"]
pub mod canonical_http_cache;
pub mod http {
    pub use crate::canonical_http_cache as cache;
}
#[path = "$here/mod.rs"]
pub mod discovery;
EOF
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$temp/discovery-root.rs" -o "$temp/robots.rmeta"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 -D warnings --emit metadata \
  "$here/robots_oracle.rs" -o "$temp/oracle.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$temp/discovery-root.rs" -o "$temp/robots-tests"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings "$here/robots_oracle.rs" -o "$temp/robots-oracle"
isolate=(/usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs /usr/bin/unshare --user --map-current-user --net --pid --fork)
"${clean[@]}" "${isolate[@]}" "$temp/robots-tests"
"${clean[@]}" "${isolate[@]}" "$temp/robots-oracle" > "$temp/rust.txt"

# mount only node, the compiler and the three actual source inputs
"${clean[@]}" /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs "$bwrap" \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 1048576 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --dev /dev \
  --ro-bind "$node" "$node" --chdir /fixture \
  --ro-bind "$repo/node_modules/typescript" /fixture/node_modules/typescript \
  --ro-bind "$repo/node_modules/etag" /fixture/node_modules/etag \
  --ro-bind "$repo/server/controllers/static/index.ts" /fixture/static.ts \
  --ro-bind "$repo/server/services/public/content.ts" /fixture/content.ts \
  --ro-bind "$repo/server/lib/httpCachePolicy.ts" /fixture/httpCachePolicy.ts \
  --ro-bind "$repo/shared/lib/objects.ts" /fixture/objects.ts \
  --ro-bind "$here/node-robots-oracle.cjs" /fixture/node-robots-oracle.cjs \
  --ro-bind "$here/robots_cases.tsv" /fixture/robots_cases.tsv \
  --ro-bind "$here/assetlinks_cases.tsv" /fixture/assetlinks_cases.tsv \
  --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- "$node" --max-old-space-size=96 /fixture/node-robots-oracle.cjs > "$temp/node.txt"
diff -u --label node --label rust "$temp/node.txt" "$temp/rust.txt"
printf 'Node/Rust discovery projections matched: %s robots and %s assetlinks cases\n' \
  "$(wc -l < "$here/robots_cases.tsv")" "$(wc -l < "$here/assetlinks_cases.tsv")"
