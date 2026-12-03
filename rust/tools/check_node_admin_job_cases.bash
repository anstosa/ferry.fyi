#!/usr/bin/bash
# replay reviewed mocked cases within one private namespace
set -Eeuo pipefail

repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)"
node=/home/ubuntu/n/bin/node
bwrap=/usr/bin/bwrap
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" |
  sha256sum --check --status

extra_inputs=()
# select one reviewed fixture batch without allowing arbitrary paths
case "$#:${1-}" in
  0:)
    files=(
      tests/server/admin/{operations-route,support-moderation-content-route,ads-route,notifications-route,features-route,tickets-route,operations}.test.ts
      tests/server/{wsf-refresh,weather-ingestion,tide-ingestion,push-notification-policy}.test.ts
    )
    ;;
  1:--public-read)
    files=(
      tests/server/{ferry-read-route-contracts,schedule-api,revenuecat-webhook-route,feature-api,tickets-route}.test.ts
    )
    ;;
  1:--edge)
    files=(
      tests/server/{camera-detection-debugger,camera-detection-ai,leaderboard-native-methods,ios-migration}.test.ts
    )
    ;;
  1:--owner)
    files=(
      tests/server/p2-owner-mutation-contracts.test.ts
      tests/server/admin/{authorization,confirmation}.test.ts
    )
    ;;
  1:--lifecycle)
    files=(
      tests/server/{leaderboard-policy-routes,supporter-route,ssr-static-router,ssr-canonical-resolver,camera-detection-ai}.test.ts
      tests/server/admin/operations.test.ts
    )
    # resolve the configured alias before Vitest replaces it with server helpers
    extra_inputs=(client/lib/leaderboards.ts)
    ;;
  1:--job-tail)
    files=(
      tests/server/{wsf-refresh,public-fare-query,revenuecat-webhook-route,ad-tracking-service,p2-ad-cleanup-cadence}.test.ts
    )
    ;;
  *)
    printf 'usage: %s [--public-read|--edge|--owner|--lifecycle|--job-tail]\n' "${0##*/}" >&2
    exit 2
    ;;
esac
fixture_env=()
# selected auth fixtures require a synthetic issuer on import
if [[ $# == 1 ]]; then
  fixture_env=(--setenv AUTH0_DOMAIN fixture.example.invalid --setenv AUTH0_CLIENT_AUDIENCE https://fixture.example.invalid/api)
fi
# the browser module imports its initial shell before per-test dist injection
if [[ ${1-} == --lifecycle ]]; then
  fixture_env+=(--setenv FERRY_TEST_STATIC_FIXTURE 1)
fi
mounts=()
# expose only test inputs without copying them or exposing the host checkout root
for entry in package.json tsconfig.json vitest.config.ts server shared "${extra_inputs[@]}" "${files[@]}"; do
  mounts+=(--ro-bind "$repo/$entry" "/fixture/$entry")
done
host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"

/usr/bin/env -i /usr/bin/timeout 45s /usr/bin/prlimit --core=0 --fsize=8388608 --nofile=256 -- \
  /usr/bin/setpriv --no-new-privs "$bwrap" \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 8388608 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --proc /proc --dev /dev --dir /tmp --chdir /fixture \
  --ro-bind "$node" "$node" --ro-bind "$repo/node_modules" /fixture/node_modules \
  --size 1048576 --tmpfs /fixture/node_modules/.vite-temp "${mounts[@]}" \
  --setenv PATH /usr/bin:/bin --setenv LC_ALL C --setenv TZ UTC --setenv HOME /tmp --setenv TMPDIR /tmp \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 --setenv NO_COLOR 1 \
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" "${fixture_env[@]}" \
  -- /usr/bin/bash -Eeus -o pipefail -- "${files[@]}" <<'INNER'
# require namespace isolation and the absence of host configuration and credentials
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home/ubuntu/.config -a ! -e /home/ubuntu/ferry.fyi -a ! -e /etc -a ! -e /mnt -a ! -e /run
test -z "${DATABASE_URL+x}"
# satisfy the bootstrap shell read with disposable fixture bytes, not a real build
if [[ ${FERRY_TEST_STATIC_FIXTURE-} == 1 ]]; then
  mkdir -p /fixture/dist/client
  printf '%s\n' '<html><head></head><body><div id="root"></div></body></html>' > /fixture/dist/client/index.html
fi
status=0
/home/ubuntu/n/bin/node --max-old-space-size=384 node_modules/vitest/vitest.mjs run \
  --maxWorkers 1 --no-cache --reporter=json --outputFile=/tmp/vitest-results.json "$@" >&2 || status=$?
# return the report on test failure so callers can distinguish failures from launch errors
if test -s /tmp/vitest-results.json; then
  cat /tmp/vitest-results.json
fi
exit "$status"
INNER
