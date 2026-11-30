#!/usr/bin/bash
# compare current auth and revocation closures with the isolated rust policy
set -Eeuo pipefail
test "$#" -eq 0
ulimit -c 0
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../../.." && pwd -P)"
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
node=/home/ubuntu/n/bin/node
printf '%s  %s\n' \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" |
  sha256sum --check --status
temp="$(mktemp -d /dev/shm/ferry-application-auth.XXXXXXXX)"
# retire only the binaries generated for this run
trap 'find "$temp" -depth -delete' EXIT
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C NODE_DISABLE_COMPILE_CACHE=1 TMPDIR="$temp")
isolate=(/usr/bin/timeout 15s /usr/bin/setpriv --no-new-privs /usr/bin/unshare --user --map-current-user --net --pid --fork)
# verify the shared application guard and its staged ticket consumer independently
for suite in application_auth_tests ticket_application_boundary_tests oauth_token_policy_tests; do
  source_file="$here/$suite.rs"
  "${clean[@]}" "$rust/rustfmt" --edition 2024 --check "$source_file"
  "${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
    "$source_file" -o "$temp/$suite.rmeta"
  "${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings "$source_file" -o "$temp/$suite"
  "${clean[@]}" "${isolate[@]}" "$temp/$suite"
done
cd "$repo"
"${clean[@]}" AUTH0_CLIENT_AUDIENCE=fixture-audience "${isolate[@]}" \
  "$node" rust/src/http/application-auth-node-oracle.cjs
"${clean[@]}" "${isolate[@]}" "$node" rust/src/http/oauth-token-policy-node-oracle.cjs
