#!/usr/bin/bash
# verify the held owner content service without network, database, or runtime I/O
set -Eeuo pipefail
test "$#" -eq 0
ulimit -c 0
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
bwrap=/usr/bin/bwrap
temp="$(mktemp -d /dev/shm/ferry-admin-content.XXXXXXXX)"
# remove only bounded artifacts created by this invocation
trap 'find "$temp" -depth -delete' EXIT
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C NODE_DISABLE_COMPILE_CACHE=1 TMPDIR="$temp")
cd "$repo"
"${clean[@]}" "$node" --check "$here/admin_content_service_actual_oracle.cjs"
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check \
  "$repo/rust/src/discovery/robots.rs" \
  "$here/admin_content_service.rs" \
  "$here/admin_content_service_tests.rs"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$here/admin_content_service_tests.rs" -o "$temp/admin-content.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$here/admin_content_service_tests.rs" -o "$temp/admin-content-tests"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings -C opt-level=3 \
  "$here/admin_content_service_tests.rs" -o "$temp/admin-content-tests-opt"
isolate=(/usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs /usr/bin/unshare --user --map-current-user --net --pid --fork)
"${clean[@]}" "${isolate[@]}" "$temp/admin-content-tests"
"${clean[@]}" "${isolate[@]}" "$temp/admin-content-tests-opt"

# expose only the compiler, exact TypeScript closure, and inert oracle to Node
"${clean[@]}" /usr/bin/timeout 10s /usr/bin/setpriv --no-new-privs "$bwrap" \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 1048576 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --dev /dev \
  --ro-bind "$node" "$node" --dir /fixture --chdir /fixture \
  --dir /fixture/node_modules --ro-bind "$repo/node_modules/typescript" /fixture/node_modules/typescript \
  --dir /fixture/rust --dir /fixture/rust/src --dir /fixture/rust/src/api \
  --ro-bind "$here/admin_content_service_actual_oracle.cjs" /fixture/rust/src/api/admin_content_service_actual_oracle.cjs \
  --dir /fixture/server --dir /fixture/server/lib --dir /fixture/server/lib/admin \
  --ro-bind "$repo/server/lib/admin/content.ts" /fixture/server/lib/admin/content.ts \
  --dir /fixture/server/services --dir /fixture/server/services/public \
  --ro-bind "$repo/server/services/public/content.ts" /fixture/server/services/public/content.ts \
  --dir /fixture/shared --dir /fixture/shared/lib \
  --ro-bind "$repo/shared/lib/objects.ts" /fixture/shared/lib/objects.ts \
  --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  -- "$node" --max-old-space-size=96 /fixture/rust/src/api/admin_content_service_actual_oracle.cjs
