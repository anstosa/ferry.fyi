#!/usr/bin/bash
# verify the complete candidate-only options classification without network access
set -Eeuo pipefail
test "$#" -eq 0
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
bwrap=/usr/bin/bwrap

printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" |
  sha256sum --check --status
printf '%s  %s\n' \
  4d2f5afc192178c5b0dc418d2da5826d52a8b6998771b011aede7fdba9118140 "$repo/node_modules/express/index.js" \
  6d7e08355025786982d17042fc0355b6a5e9339545dc27e2782b3aaa28a7bc04 "$repo/node_modules/express/lib/application.js" \
  4f35e8273a5e78c35e778d14e4a8c80a81ca3e1fc8047dc87d2077b860404572 "$repo/node_modules/express/lib/express.js" \
  a9fda39c4472aeaa4d696f4324f58cc1d036f84ed04145d6d56a12a59578e751 "$repo/node_modules/express/lib/request.js" \
  efe24afe2978d0bf2ad52d5b163a7af0d25d965e5dfc75979c4fcc883c60a510 "$repo/node_modules/express/lib/response.js" \
  fcc39d49329e5701e3fbd195060834398434b8e136a59949a654f6f402f6e31b "$repo/node_modules/router/index.js" \
  569771db2d3ade3d695ae9259063e8b685ed734e78c2e0ff7648e0a6bf436119 "$repo/node_modules/router/lib/layer.js" \
  77e83b1ceca13bdbdaf42b79d90527489c46249db2ad4226e328352dfe68f83d "$repo/node_modules/router/lib/route.js" \
  ea5c1ee247ad5204dad41a86326197d9d85a3bc46e8c9078cc4f1f323a828697 "$repo/node_modules/cors/lib/index.js" \
  569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39 "$repo/node_modules/typescript/lib/typescript.js" |
  sha256sum --check --status

temp="$(mktemp -d /dev/shm/ferry-all-options.XXXXXXXX)"
# retire this check's bounded output
trap 'find "$temp" -depth -delete' EXIT

run_preview() {
  local output=$1
  /usr/bin/env -i /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs "$bwrap" \
    --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
    --die-with-parent --new-session --clearenv --size 1048576 --tmpfs / \
    --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --dev /dev \
    --ro-bind "$node" "$node" --chdir /fixture \
    --ro-bind "$repo/node_modules" /fixture/node_modules \
    --ro-bind "$repo/tests/fixtures/backend-operations/inventory.json" /fixture/inventory.json \
    --ro-bind "$repo/shared/contracts/backendOperations.ts" /fixture/backendOperations.ts \
    --dir /fixture/source \
    --ro-bind "$repo/server/controllers/api/index.ts" /fixture/source/apiIndex.ts \
    --ro-bind "$repo/server/lib/httpApiPolicy.ts" /fixture/source/apiPolicy.ts \
    --ro-bind "$repo/server/server.ts" /fixture/source/app.ts \
    --ro-bind "$repo/server/controllers/static/browser.ts" /fixture/source/browser.ts \
    --ro-bind "$repo/server/lib/httpCachePolicy.ts" /fixture/source/cache.ts \
    --ro-bind "$repo/server/development.ts" /fixture/source/development.ts \
    --ro-bind "$repo/server/controllers/api/leaderboardAutomaticNative.ts" /fixture/source/native.ts \
    --ro-bind "$repo/server/controllers/static/adReports.ts" /fixture/source/reports.ts \
    --ro-bind "$repo/server/controllers/revenueCatWebhook.ts" /fixture/source/revenueCat.ts \
    --ro-bind "$repo/server/lib/serverRuntime.ts" /fixture/source/runtime.ts \
    --ro-bind "$repo/server/lib/httpSecurity.ts" /fixture/source/security.ts \
    --ro-bind "$repo/server/controllers/static/index.ts" /fixture/source/static.ts \
    --ro-bind "$here/preview_all_options_inventory.cjs" /fixture/preview.cjs \
    --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
    -- "$node" --max-old-space-size=96 /fixture/preview.cjs > "$output"
}

# require byte-identical repeated evidence
run_preview "$temp/first.json"
run_preview "$temp/second.json"
cmp "$temp/first.json" "$temp/second.json"

jq -e '
  .schema == "ferry-p2-candidate-all-effective-options-v1" and
  .canonicalMutation == false and .runtimeAuthority == false and .p2Complete == false and
  .binding.manifestVersion == "p2-82b4401fd3f6f950ad74850ed7925a15f5e51d65efe8475b6746d9497f608680" and
  (.canonicalRows | length) == 150 and
  ([.canonicalRows[].optionsClass | select(. == null or . == "")] | length) == 0 and
  (.candidateOperations | length) == 9 and
  (.remainingRuntimeGates | length) == 4 and
  ([.remainingRuntimeGates[] | select(.resolvedByInference != false)] | length) == 0 and
  .transport.implementationHashes == {
    cors: "ea5c1ee247ad5204dad41a86326197d9d85a3bc46e8c9078cc4f1f323a828697",
    express: "4d2f5afc192178c5b0dc418d2da5826d52a8b6998771b011aede7fdba9118140",
    expressApplication: "6d7e08355025786982d17042fc0355b6a5e9339545dc27e2782b3aaa28a7bc04",
    expressFactory: "4f35e8273a5e78c35e778d14e4a8c80a81ca3e1fc8047dc87d2077b860404572",
    expressRequest: "a9fda39c4472aeaa4d696f4324f58cc1d036f84ed04145d6d56a12a59578e751",
    expressResponse: "efe24afe2978d0bf2ad52d5b163a7af0d25d965e5dfc75979c4fcc883c60a510",
    router: "fcc39d49329e5701e3fbd195060834398434b8e136a59949a654f6f402f6e31b",
    routerLayer: "569771db2d3ade3d695ae9259063e8b685ed734e78c2e0ff7648e0a6bf436119",
    routerRoute: "77e83b1ceca13bdbdaf42b79d90527489c46249db2ad4226e328352dfe68f83d",
    typescript: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39"
  } and
  ([.observations.production[] | select(.response.status == 200 and .response.headers.allow != null)] | length) == 4 and
  ([.observations.production[] | select(.response.status == 204)] | length) == 2 and
  ([.observations.development[] | select(.response.status == 598)] | length) == 3
' "$temp/first.json" >/dev/null

printf 'candidate-only OPTIONS inventory: 150 canonical rows classified; 9 actual-factory candidates and early API/redirect behavior verified; API routes/native/static/development remain 4 explicit runtime gates\n'
