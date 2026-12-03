#!/usr/bin/env bash
set -euo pipefail

# confine all generated changes to a bounded tmpfs
[[ $# == 0 ]]
repo=$(realpath -- "$(dirname -- "${BASH_SOURCE[0]}")/../..")
node=/home/ubuntu/n/bin/node
bwrap=/usr/bin/bwrap
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" \
  | sha256sum --check --status -
mounts=()
# expose only inventory inputs and existing read-only tools
for item in server shared client tests scripts docs tsconfig.json package.json \
  rust/tools/preview_renderer_inventory_reconciliation.mjs \
  rust/tools/build_renderer_inventory_packet.mjs \
  .omx/plans/rust-backend/adr.md \
  .omx/performance/backend/rust-rewrite-20261113/p2/operations-v5-{canonical-adoption,renderer-reconciliation-preview}-v1.json; do
  [[ $(realpath -- "$repo/$item") == "$repo/$item" ]]
  mounts+=(--ro-bind "$repo/$item" "/canonical/$item")
done

exec /usr/bin/env -i /usr/bin/timeout 180s \
  /usr/bin/prlimit --core=0 --fsize=16777216 --nofile=256 -- \
  /usr/bin/setpriv --no-new-privs "$bwrap" \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 8388608 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --proc /proc --dev /dev --size 100663296 --tmpfs /trial --chdir /trial \
  --ro-bind "$node" "$node" --ro-bind "$repo/node_modules" /canonical/node_modules \
  "${mounts[@]}" --setenv PATH /usr/bin:/bin --setenv LC_ALL C --setenv TZ UTC \
  --setenv HOME /trial --setenv TMPDIR /trial --setenv NODE_DISABLE_COMPILE_CACHE 1 \
  --setenv HOST_NET "$(stat -Lc '%d:%i' /proc/self/ns/net)" \
  --setenv HOST_PID "$(stat -Lc '%d:%i' /proc/self/ns/pid)" \
  -- "$node" /canonical/rust/tools/build_renderer_inventory_packet.mjs
