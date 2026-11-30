#!/usr/bin/bash
# verify candidate static and development options evidence without live runtime effects
set -Eeuo pipefail
test "$#" -eq 0

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
bwrap=/usr/bin/bwrap
jq=/home/linuxbrew/.linuxbrew/bin/jq
static_preview="$here/preview_static_options_inventory.cjs"
development_preview="$here/preview_development_public_options_inventory.cjs"

# require both independently owned candidate programs before entering isolation
test -f "$static_preview"
test -f "$development_preview"

# pin the execution tools, canonical binding, selected owners, and named dependencies
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" \
  d210b17592835496878491254bf6dae978ec86936c726a0adb43d4679c7b3850 "$jq" \
  4a0f568ab8104c99fc24a85e3a2a26bc768829d4417c89055fad6392cf17c283 "$static_preview" \
  d242c2c81cc311836dbb1e581de3a61f50a9e938d2a00911989691d0604e6116 "$development_preview" \
  ca1d16a2c473f6316240face62cde823f4b79d596ef309138217191342395f58 "$repo/tests/fixtures/backend-operations/inventory.json" \
  132a4ac6e10a581e74f182dfde564ebb98a528b744ed4ae056e983a84d3cf591 "$repo/shared/contracts/backendOperations.ts" \
  83ae40846c5bb4843585bbd93c49b438ceaa43bb4579140db338886f185670fd "$repo/server/controllers/api/cameraDetectionDebugger.ts" \
  7685dc7cc2ef6b9b30a23197a84bac4acdd57112d1f9e7cacae0c635f54cfe07 "$repo/server/controllers/static/browser.ts" \
  c06e1aece7c4518cd0af50014c05302349a9634a8c19894daa2e6f4e18acf93e "$repo/server/controllers/static/index.ts" \
  896824d9af005f6004bf006030a21e914b2ba4bd6c396dd99c3fe7be1b15de0b "$repo/server/development.ts" \
  2a800de0e1b1c078f731d9422f7a8d0a427a358ab0273b239350914ee5d26ff7 "$repo/server/server.ts" |
  sha256sum --check --status
printf '%s  %s\n' \
  4d2f5afc192178c5b0dc418d2da5826d52a8b6998771b011aede7fdba9118140 "$repo/node_modules/express/index.js" \
  9645053f08f43135ec21f46ae434e49e10528c9062fde7776b150f38a2335afe "$repo/node_modules/express/package.json" \
  6d7e08355025786982d17042fc0355b6a5e9339545dc27e2782b3aaa28a7bc04 "$repo/node_modules/express/lib/application.js" \
  4f35e8273a5e78c35e778d14e4a8c80a81ca3e1fc8047dc87d2077b860404572 "$repo/node_modules/express/lib/express.js" \
  a9fda39c4472aeaa4d696f4324f58cc1d036f84ed04145d6d56a12a59578e751 "$repo/node_modules/express/lib/request.js" \
  efe24afe2978d0bf2ad52d5b163a7af0d25d965e5dfc75979c4fcc883c60a510 "$repo/node_modules/express/lib/response.js" \
  c1096402314a1452455682accc705d8ba5ea22bd941104eddd0f26d880359926 "$repo/node_modules/express-rate-limit/dist/index.cjs" \
  cf9f6a0150fbd9eb49971bac2760a3a0e143b06fac8ce6c0edd3d300cf9f2097 "$repo/node_modules/express-rate-limit/package.json" \
  fcc39d49329e5701e3fbd195060834398434b8e136a59949a654f6f402f6e31b "$repo/node_modules/router/index.js" \
  b77062595f89476fab6acbcde5fa8dfac3be7d7b9b0b0b69d48c84ebc13c9a06 "$repo/node_modules/router/package.json" \
  569771db2d3ade3d695ae9259063e8b685ed734e78c2e0ff7648e0a6bf436119 "$repo/node_modules/router/lib/layer.js" \
  77e83b1ceca13bdbdaf42b79d90527489c46249db2ad4226e328352dfe68f83d "$repo/node_modules/router/lib/route.js" \
  99c9b9400cceac3cbfe553bcfc529b5c823326f4a142b169ffd53e843c551e13 "$repo/node_modules/serve-static/index.js" \
  4f2884fa761dee155f31cb960d792c2900dbaa6aecbe6ebcc3bcfd7e754706b8 "$repo/node_modules/serve-static/package.json" \
  17d2352806284e6ff6880542c54e9086cc471ea8b69c4ff44eabe21bce978db7 "$repo/node_modules/send/index.js" \
  303cfb195f13651e5174c23310e6a71e319b4bf85f9afe9e16b16567cbab02f8 "$repo/node_modules/send/package.json" \
  569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39 "$repo/node_modules/typescript/lib/typescript.js" \
  9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9 "$repo/node_modules/typescript/package.json" \
  c9586ac07b42763a8a7f6aac6b4a805d70f057bd8c67c43da81c0cc4e5da8293 "$repo/node_modules/vite/package.json" \
  332fbd6dca91e7a8937398dabf967df2d66e53908a1174a648860346fff40c61 "$repo/node_modules/compression/index.js" \
  0b7fae36342883daa0f2ffeb91de83d702e8e02e7186feb2d6f62e0b25d37f0a "$repo/node_modules/compression/package.json" |
  sha256sum --check --status

temp="$(mktemp -d /dev/shm/ferry-static-options.XXXXXXXX)"
# retire this check's bounded synthetic files and receipts
trap 'find "$temp" -depth -delete' EXIT

# materialize only inert files needed to exercise static lookup precedence
mkdir -p "$temp/dist/.well-known" "$temp/dist/assets"
printf '%s\n' '<!doctype html><html><body>fixture</body></html>' >"$temp/dist/index.html"
printf '%s\n' 'globalThis.__fixtureAsset = true;' >"$temp/dist/assets/app.js"
printf '%s\n' '{}' >"$temp/dist/openapi.json"
printf '%s\n' 'Contact: mailto:security@fixture.invalid' >"$temp/dist/.well-known/security.txt"
printf '%s\n' '# fixture' >"$temp/dist/llms.txt"

# execute the static candidate with only its selected owners and fixture inputs
run_static_preview() {
  local output=$1
  /usr/bin/env -i /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs "$bwrap" \
    --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
    --die-with-parent --new-session --clearenv --size 1048576 --tmpfs / \
    --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --dev /dev \
    --ro-bind "$node" "$node" --chdir /fixture \
    --ro-bind "$repo/node_modules" /fixture/node_modules \
    --ro-bind "$repo/tests/fixtures/backend-operations/inventory.json" /fixture/inventory.json \
    --dir /fixture/source \
    --ro-bind "$repo/server/controllers/static/browser.ts" /fixture/source/browser.ts \
    --ro-bind "$repo/server/controllers/static/index.ts" /fixture/source/static.ts \
    --ro-bind "$temp/dist" /fixture/dist \
    --ro-bind "$static_preview" /fixture/preview.cjs \
    --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
    -- "$node" --max-old-space-size=96 /fixture/preview.cjs \
    --emit-json --dist /fixture/dist >"$output"
}

# execute the development candidate with its exact source-root path layout
run_development_preview() {
  local output=$1
  /usr/bin/env -i /usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs "$bwrap" \
    --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
    --die-with-parent --new-session --clearenv --size 1048576 --tmpfs / \
    --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --dev /dev \
    --ro-bind "$node" "$node" --chdir /fixture \
    --ro-bind "$repo/node_modules" /fixture/node_modules \
    --ro-bind "$repo/tests/fixtures/backend-operations/inventory.json" /fixture/inventory.json \
    --ro-bind "$repo/shared/contracts/backendOperations.ts" /fixture/backendOperations.ts \
    --dir /fixture/source --dir /fixture/source/server \
    --dir /fixture/source/server/controllers --dir /fixture/source/server/controllers/api \
    --dir /fixture/source/server/controllers/static \
    --ro-bind "$repo/server/controllers/api/cameraDetectionDebugger.ts" /fixture/source/server/controllers/api/cameraDetectionDebugger.ts \
    --ro-bind "$repo/server/controllers/static/index.ts" /fixture/source/server/controllers/static/index.ts \
    --ro-bind "$repo/server/development.ts" /fixture/source/server/development.ts \
    --ro-bind "$repo/server/server.ts" /fixture/source/server/server.ts \
    --ro-bind "$temp/dist" /fixture/dist \
    --ro-bind "$development_preview" /fixture/preview.cjs \
    --setenv LC_ALL C --setenv NODE_DISABLE_COMPILE_CACHE 1 \
    -- "$node" --max-old-space-size=96 /fixture/preview.cjs \
    --emit-json --dist /fixture/dist >"$output"
}

# obtain repeated static receipts before trusting either candidate result
run_static_preview "$temp/static-first.json"
run_static_preview "$temp/static-second.json"
cmp "$temp/static-first.json" "$temp/static-second.json"
run_development_preview "$temp/development-first.json"
run_development_preview "$temp/development-second.json"
cmp "$temp/development-first.json" "$temp/development-second.json"

# bind the joint receipt to the unchanged canonical manifest identity
manifest_version="$($jq -r '.manifestVersion' "$repo/tests/fixtures/backend-operations/inventory.json")"
semantic_hash="$($jq -r '.semanticHash' "$repo/tests/fixtures/backend-operations/inventory.json")"
test "$manifest_version" = "p2-82b4401fd3f6f950ad74850ed7925a15f5e51d65efe8475b6746d9497f608680"
test "$semantic_hash" = "82b4401fd3f6f950ad74850ed7925a15f5e51d65efe8475b6746d9497f608680"

# compose a deterministic joint receipt without mutating the canonical manifest
"$jq" -n \
  --slurpfile static "$temp/static-first.json" \
  --slurpfile development "$temp/development-first.json" \
  --arg manifestVersion "$manifest_version" \
  --arg semanticHash "$semantic_hash" \
  '{
    schema: "ferry-p2-candidate-static-development-options-receipt-v1",
    binding: {manifestVersion: $manifestVersion, semanticHash: $semanticHash},
    canonicalMutation: false,
    runtimeAuthority: false,
    static: $static[0],
    development: $development[0]
  }' >"$temp/joint-first.json"
"$jq" -n \
  --slurpfile static "$temp/static-second.json" \
  --slurpfile development "$temp/development-second.json" \
  --arg manifestVersion "$manifest_version" \
  --arg semanticHash "$semantic_hash" \
  '{
    schema: "ferry-p2-candidate-static-development-options-receipt-v1",
    binding: {manifestVersion: $manifestVersion, semanticHash: $semanticHash},
    canonicalMutation: false,
    runtimeAuthority: false,
    static: $static[0],
    development: $development[0]
  }' >"$temp/joint-second.json"
cmp "$temp/joint-first.json" "$temp/joint-second.json"

# reject adoption claims or missing explicit runtime-gate evidence
"$jq" -e '
  .schema == "ferry-p2-candidate-static-development-options-receipt-v1" and
  .canonicalMutation == false and .runtimeAuthority == false and
  .binding.manifestVersion == "p2-82b4401fd3f6f950ad74850ed7925a15f5e51d65efe8475b6746d9497f608680" and
  .binding.semanticHash == "82b4401fd3f6f950ad74850ed7925a15f5e51d65efe8475b6746d9497f608680" and
  .static.schema == "ferry-p2-candidate-static-browser-options-v1" and
  .static.candidateKind == "production-static-browser-options" and
  .static.candidateOnly == true and .static.canonicalMutation == false and
  .static.runtimeAuthority == false and .static.p2Complete == false and
  (.static.rows | length) == 11 and (.static.observations | length) == 11 and
  ([.static.rows[].canonicalId] | unique | length) == 11 and
  (([.static.rows[].canonicalId] | sort) == ([
    "http.static.get.index-html",
    "http.static-policy.get.robots-txt",
    "http.static-policy.get.sitemap-xml",
    "http.static-policy.get.llms-txt",
    "http.static-policy.get.openapi-json",
    "http.static-policy.get.well-known-security-txt",
    "http.static-policy.get.well-known-assetlinks-json",
    "http.static.get.asset-wildcard",
    "http.browser.get.index-html.shadowed",
    "http.browser.get.wildcard",
    "http.browser.get.ssr-logical-routes"
  ] | sort)) and
  ([.static.observations[] | select(.status == 200 and .allow == "GET, HEAD" and .contentType == "text/plain" and .bodyBytes == 9 and .ended == true and .passedToNext == false)] | length) == 10 and
  ([.static.observations[] | select(.canonicalId == "http.browser.get.ssr-logical-routes" and .status == null and .allow == null and .outcomeCategory == "logical-metadata-no-independent-route" and (.unresolvedGate | type == "string"))] | length) == 1 and
  ([.static.observations[] | select(.status == 404)] | length) == 0 and
  .static.unresolvedGates == [{canonicalId:"http.browser.get.ssr-logical-routes",reason:"logical SSR authority metadata has no independent physical route",resolvedByInference:false}] and
  .static.sourcePins["tests/fixtures/backend-operations/inventory.json"] == "ca1d16a2c473f6316240face62cde823f4b79d596ef309138217191342395f58" and
  .static.sourcePins["server/controllers/static/browser.ts"] == "7685dc7cc2ef6b9b30a23197a84bac4acdd57112d1f9e7cacae0c635f54cfe07" and
  .static.sourcePins["server/controllers/static/index.ts"] == "c06e1aece7c4518cd0af50014c05302349a9634a8c19894daa2e6f4e18acf93e" and
  .static.dependencyPins.compression.sha256 == "332fbd6dca91e7a8937398dabf967df2d66e53908a1174a648860346fff40c61" and
  .static.dependencyPins.express.sha256 == "4d2f5afc192178c5b0dc418d2da5826d52a8b6998771b011aede7fdba9118140" and
  .static.dependencyPins.expressApplication.sha256 == "6d7e08355025786982d17042fc0355b6a5e9339545dc27e2782b3aaa28a7bc04" and
  .static.dependencyPins.expressFactory.sha256 == "4f35e8273a5e78c35e778d14e4a8c80a81ca3e1fc8047dc87d2077b860404572" and
  .static.dependencyPins.expressRequest.sha256 == "a9fda39c4472aeaa4d696f4324f58cc1d036f84ed04145d6d56a12a59578e751" and
  .static.dependencyPins.expressResponse.sha256 == "efe24afe2978d0bf2ad52d5b163a7af0d25d965e5dfc75979c4fcc883c60a510" and
  .static.dependencyPins.expressRateLimit.sha256 == "c1096402314a1452455682accc705d8ba5ea22bd941104eddd0f26d880359926" and
  .static.dependencyPins.router.sha256 == "fcc39d49329e5701e3fbd195060834398434b8e136a59949a654f6f402f6e31b" and
  .static.dependencyPins.routerLayer.sha256 == "569771db2d3ade3d695ae9259063e8b685ed734e78c2e0ff7648e0a6bf436119" and
  .static.dependencyPins.routerRoute.sha256 == "77e83b1ceca13bdbdaf42b79d90527489c46249db2ad4226e328352dfe68f83d" and
  .static.dependencyPins.serveStatic.sha256 == "99c9b9400cceac3cbfe553bcfc529b5c823326f4a142b169ffd53e843c551e13" and
  .static.dependencyPins.typescript.sha256 == "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39" and
  .development.schema == "ferry-p2-candidate-development-public-options-v1" and
  .development.candidateKind == "development-public-options-inventory" and
  .development.candidateOnly == true and .development.canonicalMutation == false and
  .development.runtimeAuthority == false and .development.p2Complete == false and
  .development.binding.manifestVersion == "p2-82b4401fd3f6f950ad74850ed7925a15f5e51d65efe8475b6746d9497f608680" and
  .development.binding.semanticHash == "82b4401fd3f6f950ad74850ed7925a15f5e51d65efe8475b6746d9497f608680" and
  .development.binding.inventorySha256 == "ca1d16a2c473f6316240face62cde823f4b79d596ef309138217191342395f58" and
  .development.binding.contractSha256 == "132a4ac6e10a581e74f182dfde564ebb98a528b744ed4ae056e983a84d3cf591" and
  (.development.rows | length) == 12 and (.development.observations | length) == 12 and
  (([.development.observations[].canonicalId | select(. != null)] | sort) == ([
    "http.static-policy.get.robots-txt",
    "http.static-policy.get.sitemap-xml",
    "http.static-policy.get.llms-txt",
    "http.static-policy.get.openapi-json",
    "http.static-policy.get.well-known-security-txt",
    "http.static-policy.get.well-known-assetlinks-json",
    "http.development-camera-pages.get.dev-camera-detection",
    "http.development-camera-pages.get.dev-camera-detection-editor",
    "http.development-camera-pages.get.dev-camera-detection-ai",
    "http.development-camera-pages.get.dev-camera-detection-benchmarks",
    "http.development-camera-pages.get.dev-camera-detection-capture",
    "http.development-boundary.all.vite"
  ] | sort)) and
  ([.development.observations[] | select(.outcome == "observed-response" and .status == 200 and .allow == "GET, HEAD" and .contentType == "text/plain" and .bodyBytes == 9 and .ended == true and .passedToNext == false)] | length) == 11 and
  ([.development.observations[] | select(.status == 404)] | length) == 0 and
  ([.development.observations[] | select(.outcome == "explicit-unresolved-runtime-gate" and .gate == "vite.middlewares" and (has("status") or has("allow")))] | length) == 0 and
  ([.development.observations[] | select(.outcome == "explicit-unresolved-runtime-gate" and .gate == "vite.middlewares" and .canonicalId == "http.development-boundary.all.vite" and .passedToNext == true)] | length) == 1
' "$temp/joint-first.json" >/dev/null

receipt_digest="$(sha256sum "$temp/joint-first.json" | cut -d ' ' -f 1)"
printf '%s; receipt sha256 %s\n' \
  'candidate-only static/development OPTIONS inventory: repeatable isolated receipts verified; canonical manifest unchanged' \
  "$receipt_digest"
