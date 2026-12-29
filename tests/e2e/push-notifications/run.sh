#!/bin/sh
# give the browser a private desktop, private session bus and only loopback
set -eu
cd "$(dirname "$0")"
exec unshare --user --map-root-user --net sh -c '
  ip link set lo up
  exec dbus-run-session -- xvfb-run -a env FERRY_PUSH_FIXTURE_PRIVATE_DESKTOP=1 node browser-check.mjs "$@"
' sh "$@"
