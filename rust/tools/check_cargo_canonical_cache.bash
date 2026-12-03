#!/usr/bin/bash
# prove pinned cargo consumes exact native sparse and archive cache bytes offline
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
brew=/home/linuxbrew/.linuxbrew
rust="$brew/Cellar/rust/1.97.1/bin"
temp="$(mktemp -d /dev/shm/ferry-cargo-canonical.XXXXXXXX)"
trap 'find "$temp" -depth -delete' EXIT
printf '%s  %s\n' \
  fa1e0db00084edf1f63014e3205f69df717b1da8553f0c7ff5979c7d6eab5fcf "$rust/cargo" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  c2b62c63307b54818cb9827ac6da9c37e9f02dbb3d895860fbf870b932aa48ad "$here/cargo_canonical_cache_fixture.py" \
  c09e841d626442e3e1f1c2587bed0b75a3c81048702d23dd4c34aa9c0cac1d08 "$here/audit_cargo_sparse_cache.py" \
  1a1070d5d0e99c18729258fd4e534ece16683c9db82fd252023857203fe67aa3 "$here/audit_cargo_source_join.py" \
  02915af135d5576a5f5fdc4b1d533c1fba669a5b0b4e41e91c2c5627af4ef4b7 "$here/audit_cargo_stage.py" \
  bae78cb9b6b1f788a1ae8ddd1ea4fcaec889a977bf0442eb6b91bfb0017491ad "$here/audit_cargo_targets.py" \
  c4a052acc9c9a1fb1b5185487fe25d1c6ab7fc0151014c386eabd42799f0ac89 "$here/cargo_capture_custody.py" \
  045de23aea711f14c0adb84c6f428453b8f09270a9f3c5b6feb868e1d24f9277 "$here/crate_archive_inventory.py" \
  9936009baa445128b942d4d997515e4417aec0e027755d50ad0824643004e7ea "$here/verify_cargo_capture_custody.py" |
  sha256sum --check --status
mkdir "$temp/tools"
mkdir "$temp/input"
cp -- "$here"/{cargo_canonical_cache_fixture.py,audit_cargo_sparse_cache.py,audit_cargo_source_join.py,audit_cargo_stage.py,audit_cargo_targets.py,cargo_capture_custody.py,crate_archive_inventory.py,verify_cargo_capture_custody.py} "$temp/tools/"
fixture="$temp/tools/cargo_canonical_cache_fixture.py"
printf '%s  %s\n' \
  c2b62c63307b54818cb9827ac6da9c37e9f02dbb3d895860fbf870b932aa48ad "$fixture" \
  c09e841d626442e3e1f1c2587bed0b75a3c81048702d23dd4c34aa9c0cac1d08 "$temp/tools/audit_cargo_sparse_cache.py" \
  1a1070d5d0e99c18729258fd4e534ece16683c9db82fd252023857203fe67aa3 "$temp/tools/audit_cargo_source_join.py" \
  02915af135d5576a5f5fdc4b1d533c1fba669a5b0b4e41e91c2c5627af4ef4b7 "$temp/tools/audit_cargo_stage.py" \
  bae78cb9b6b1f788a1ae8ddd1ea4fcaec889a977bf0442eb6b91bfb0017491ad "$temp/tools/audit_cargo_targets.py" \
  c4a052acc9c9a1fb1b5185487fe25d1c6ab7fc0151014c386eabd42799f0ac89 "$temp/tools/cargo_capture_custody.py" \
  045de23aea711f14c0adb84c6f428453b8f09270a9f3c5b6feb868e1d24f9277 "$temp/tools/crate_archive_inventory.py" \
  9936009baa445128b942d4d997515e4417aec0e027755d50ad0824643004e7ea "$temp/tools/verify_cargo_capture_custody.py" |
  sha256sum --check --status
host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
common=(
  /usr/bin/env -i /usr/bin/timeout 40s
  /usr/bin/prlimit --fsize=8388608 --cpu=30 --core=0 --nofile=128 --
  /usr/bin/setpriv --no-new-privs
  /usr/bin/bwrap
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts
  --die-with-parent --new-session --clearenv --size 33554432 --tmpfs /
  --ro-bind /usr /usr
  --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin
  --ro-bind "$brew" "$brew"
  --proc /proc --dev /dev --dir /dev/shm --dir /fixture
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid"
  --setenv PATH /usr/bin:/bin --setenv LC_ALL C --setenv TZ UTC
  --setenv FERRY_CARGO "$rust/cargo" --setenv FERRY_RUSTC "$rust/rustc"
)
# generate only inert fixture inputs in the first isolated phase
"${common[@]}" \
  --bind "$temp/input" /output \
  --ro-bind "$fixture" /fixture/cargo_canonical_cache_fixture.py \
  --chdir /fixture \
  -- /usr/bin/bash -Eeus -o pipefail <<'INNER'
# require isolated namespaces and no ambient application configuration
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home/ubuntu -a ! -e /etc -a ! -e /mnt -a ! -e /run
unset HOST_NET HOST_PID
exec /usr/bin/python3.14 -I -S -B /fixture/cargo_canonical_cache_fixture.py \
  prepare /output "$FERRY_CARGO" "$FERRY_RUSTC"
INNER

namespace=index.crates.io-1949cf8c6b5b557f
# require the exact generated operands before choosing the read-only observation mounts
printf '%s  %s\n' \
  900f568455b12d2ee85863b7ab40ea26fde40690661052c37dd7f7e1c161ed60 "$temp/input/stage/stage-fixture-0.4.2.crate" \
  756f8819c3b2d6a75e05042955cb60186f37091e38d79fca00cfe9b205c0423e "$temp/input/index/$namespace/.cache/st/ag/stage-fixture" \
  f8cff6ca5b2472d5f2f9b251bdeccc3cb00b8166de965d549d938e0d1615eb2f "$temp/input/declarations.json" \
  ef43a5bad6362d2e03705dd00cfbccf66a79a7b021acd7d098b902bc1ec162be "$temp/input/mismatched-declarations.json" \
  415e7e03d4254a75c2d5bb3ef7598475b20084fd98dd70b014c87196ac9358eb "$temp/input/mismatched-index/$namespace/.cache/st/ag/stage-fixture" |
  sha256sum --check --status
tools=(
  audit_cargo_sparse_cache.py
  audit_cargo_source_join.py
  audit_cargo_stage.py
  audit_cargo_targets.py
  cargo_capture_custody.py
  crate_archive_inventory.py
  verify_cargo_capture_custody.py
)
mounts=()
# expose only the reviewed source needed for the offline observation
for item in "${tools[@]}"; do
  mounts+=(--ro-bind "$temp/tools/$item" "/fixture/tools/$item")
done
# give each case fresh scratch and only its chosen immutable declaration and index
run_observation() {
  local action="$1" declaration="$2" index="$3"
  "${common[@]}" \
    --dir /fixture/tools --dir /fixture/input \
    --ro-bind "$fixture" /fixture/cargo_canonical_cache_fixture.py \
    "${mounts[@]}" \
    --ro-bind "$temp/input/pins.json" /fixture/input/pins.json \
    --ro-bind "$temp/input/$declaration" /fixture/input/declarations.json \
    --ro-bind "$temp/input/plan.json" /fixture/plan.json \
    --ro-bind "$temp/input/project" /fixture/project \
    --ro-bind "$temp/input/stage" /fixture/stage \
    --dir /scratch --dir /scratch/home --dir /scratch/tmp \
    --dir /scratch/cargo --dir /scratch/cargo/registry \
    --ro-bind "$temp/input/$index" /scratch/cargo/registry/index \
    --dir /scratch/cargo/registry/cache \
    --ro-bind "$temp/input/stage" "/scratch/cargo/registry/cache/$namespace" \
    --dir /scratch/cargo/registry/src \
    --setenv FERRY_FIXTURE_ACTION "$action" \
    --chdir /fixture \
    -- /usr/bin/bash -Eeus -o pipefail <<'INNER'
# prove the second phase cannot see the worktree, credentials, network or first-phase writes
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home/ubuntu -a ! -e /etc -a ! -e /mnt -a ! -e /run
test ! -w /fixture/project -a ! -w /fixture/stage -a ! -w /scratch/cargo/registry/index
test ! -w /scratch/cargo/registry/cache/index.crates.io-1949cf8c6b5b557f
test ! -w /fixture/input/declarations.json
unset HOST_NET HOST_PID
exec /usr/bin/python3.14 -I -S -B /fixture/cargo_canonical_cache_fixture.py \
  "$FERRY_FIXTURE_ACTION" /fixture/input "$FERRY_CARGO" "$FERRY_RUSTC"
INNER
}

# require exact rejection and an untouched process-launch sentinel for each negative
check_rejection() {
  local action="$1" declaration="$2" index="$3" expected="$4"
  run_observation "$action" "$declaration" "$index" |
    /usr/bin/python3.14 -I -S -B -c '
import json
import sys

# accept only one small typed refusal from the isolated negative
raw = sys.stdin.buffer.read(4097)
assert 0 < len(raw) <= 4096 and raw.count(b"\n") == 1 and raw.endswith(b"\n")
result = json.loads(raw)
assert result == {
    "action": sys.argv[1], "rejection": sys.argv[2], "cargo_invocations": 0,
    "fixture_only": True, "production_admission_authorized": False,
}
assert type(result["cargo_invocations"]) is int
assert result["fixture_only"] is True and result["production_admission_authorized"] is False
    ' "$action" "$expected"
}
check_rejection reject-declarations mismatched-declarations.json index \
  'stage-fixture 0.4.2: packaged license declaration mismatch'
check_rejection reject-sparse-declarations declarations.json mismatched-index \
  'stage-fixture 0.4.2: native sparse rust-version disagrees with packaged declaration'
printf '%s\n' 'Two metadata mismatch controls rejected before any Cargo observation invocation.' >&2
run_observation observe declarations.json index
