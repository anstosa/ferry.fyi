#!/usr/bin/bash
# check source-only startup and drain composition with inert ports
set -Eeuo pipefail
test "$#" -eq 0
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
rust=/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin
printf '%s  %s\n' \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789 "$rust/rustfmt" \
  ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d "$rust/clippy-driver" |
  sha256sum --check --status
temp="$(mktemp -d /dev/shm/ferry-application-lifecycle.XXXXXXXX)"
# remove only the files in this private generated directory
trap 'find "$temp" -depth -delete' EXIT
ulimit -c 0
clean=(/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TMPDIR="$temp")
sources=(
  "$here/application_lifecycle_control.rs"
  "$here/application_lifecycle_control_tests.rs"
  "$here/application_lifecycle_control_oracle.rs"
)
"${clean[@]}" "$rust/rustfmt" --edition 2024 --check "${sources[@]}"
"${clean[@]}" "$rust/clippy-driver" --edition 2024 --test -D warnings --emit metadata \
  "$here/application_lifecycle_control_oracle.rs" -o "$temp/application-lifecycle.rmeta"
"${clean[@]}" "$rust/rustc" --edition 2024 --test -D warnings \
  "$here/application_lifecycle_control_oracle.rs" -o "$temp/tests"
"${clean[@]}" "$rust/rustc" --edition 2024 -D warnings \
  "$here/application_lifecycle_control_oracle.rs" -o "$temp/oracle"
isolate=(
  /usr/bin/timeout 10s
  /usr/bin/setpriv --no-new-privs
  /usr/bin/unshare --user --map-current-user --net --pid --fork
)
"${clean[@]}" "${isolate[@]}" "$temp/tests"
"${clean[@]}" "${isolate[@]}" "$temp/oracle"
PYTHONDONTWRITEBYTECODE=1 /usr/bin/python3 \
  "$here/application_lifecycle_control_actual_check.py"
