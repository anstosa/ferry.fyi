#!/usr/bin/bash
# check the isolated drain with current node and pinned rust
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
temp="$(mktemp -d /dev/shm/ferry-lifecycle.XXXXXXXX)"
# remove only the files in this private generated directory
trap 'find "$temp" -depth -delete' EXIT
ulimit -c 0
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TMPDIR="$temp")
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$here/lifecycle_oracle.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$here/lifecycle_oracle.rs" -o "$temp/lifecycle.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$here/lifecycle_oracle.rs" -o "$temp/tests"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings "$here/lifecycle_oracle.rs" -o "$temp/oracle"
isolate=(/usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs /usr/bin/unshare --user --map-current-user --net --pid --fork)
"${clean[@]}" "${isolate[@]}" "$temp/tests"
"${clean[@]}" "${isolate[@]}" "$temp/oracle" > "$temp/rust.tsv"

# mount only the factory and test inputs, with no app modules or credentials
/usr/bin/env -i /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs "$bwrap" \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 1048576 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --dev /dev \
  --ro-bind "$node" "$node" --chdir /fixture \
  --ro-bind "$repo/server/lib/serverLifecycle.ts" /fixture/serverLifecycle.ts \
  --ro-bind "$here/node-lifecycle-oracle.cjs" /fixture/node-lifecycle-oracle.cjs \
  --ro-bind "$here/lifecycle_cases.tsv" /fixture/lifecycle_cases.tsv \
  --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- "$node" --max-old-space-size=96 /fixture/node-lifecycle-oracle.cjs > "$temp/node.tsv"
diff -u --label node --label rust "$temp/node.tsv" "$temp/rust.tsv"
printf 'Node/Rust shutdown ordering matched: %s cases\n' "$(wc -l < "$here/lifecycle_cases.tsv")"
