#!/usr/bin/bash
# replay and check detached ordinary options candidates against held canonical sources
set -Eeuo pipefail
test "$#" -le 1
mode="${1:---check}"
case "$mode" in
  --check|--emit) ;;
  *) printf 'usage: %s [--check|--emit]\n' "$0" >&2; exit 2 ;;
esac
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
bwrap=/usr/bin/bwrap
receipt="$repo/.omx/performance/backend/rust-rewrite-20261113/p2/ordinary-options-inventory-binding-v1.json"
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" |
  sha256sum --check --status

# expose only the binder's reviewed source inputs and both replay fixtures
files=(
  .omx/performance/backend/rust-rewrite-20261113/p2/current-static-query-binding-v1.json
  docs/backend-inventory/operation-coverage.json
  package.json
  yarn.lock
  tsconfig.json
  rust/src/http/ordinary_options_late_routes_node_oracle.cjs
  rust/src/http/ordinary_options_late_routes_node_oracle.tsv
  rust/src/http/ordinary_options_environment_node_oracle.cjs
  rust/src/http/ordinary_options_environment_node_oracle.tsv
  rust/src/api/ordinary_options_auth_tests.rs
  rust/src/supporter_source_library_check.py
  rust/tools/ordinary_options_inventory_binding.py
  rust/tools/paid_options_inventory_binding.py
  rust/tools/check_ordinary_options_inventory.bash
  rust/tools/test_ordinary_options_inventory_binding.py
  server/server.ts
  server/controllers/api/index.ts
  server/controllers/api/auth.ts
  server/controllers/api/features.ts
  server/controllers/api/leaderboards.ts
  server/controllers/api/debug.ts
  server/controllers/api/admin.ts
  server/controllers/api/admin/authorization.ts
  server/controllers/api/admin/cameraDetectionAi.ts
  server/controllers/api/cameraDetectionDebugger.ts
  server/lib/httpApiPolicy.ts
  server/lib/httpCachePolicy.ts
  server/lib/httpSecurity.ts
  shared/contracts/backendOperations.ts
  tests/fixtures/backend-operations/inventory.json
)
binds=()
# project every reviewed leaf at its immutable checkout path
for file in "${files[@]}"; do
  binds+=(--ro-bind "$repo/$file" "$repo/$file")
done

# stage, replay and project entirely inside one private offline namespace
run_binding() {
  /usr/bin/env -i /usr/bin/timeout 20s "$bwrap" \
    --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
    --die-with-parent --new-session --size 1048576 --tmpfs / \
    --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
    --dev /dev --proc /proc --size 8388608 --tmpfs /tmp --ro-bind "$node" "$node" \
    --ro-bind "$repo/node_modules" "$repo/node_modules" "${binds[@]}" \
    --chdir "$repo" --clearenv --setenv PATH /usr/bin:/bin \
    --setenv HOME /nonexistent --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
    -- /usr/bin/bash -e -o pipefail -s -- "$here/ordinary_options_inventory_binding.py" "$node" <<'BINDING'
      /usr/bin/python3.14 -I -S -B "$1" --stage /tmp/checkout
      cd /tmp/checkout
      binder=rust/tools/ordinary_options_inventory_binding.py
      /usr/bin/python3.14 -I -S -B "$binder" --validate-inputs
      "$2" rust/src/http/ordinary_options_late_routes_node_oracle.cjs > /tmp/late.tsv
      "$2" rust/src/http/ordinary_options_environment_node_oracle.cjs > /tmp/environment.tsv
      /usr/bin/python3.14 -I -S -B "$binder" --project /tmp/late.tsv /tmp/environment.tsv
BINDING
}

first="$(run_binding)"
second="$(run_binding)"
test "$first" = "$second"
case "$mode" in
  --emit) printf '%s\n' "$first" ;;
  --check)
    printf '%s\n' "$first" | cmp - "$receipt"
    printf 'ordinary OPTIONS candidate binding: 48 replay rows; canonical and runtime authority remain held\n'
    ;;
esac
