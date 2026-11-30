#!/usr/bin/bash
# verify the adopted v5 static successor without exposing host services
set -Eeuo pipefail
umask 077

# accept only the standard no-argument repository invocation
if (($# != 0)); then
  printf 'usage: rust/tools/check_node_case_v5_adopted.bash\n' >&2
  exit 64
fi

# support both direct invocation and pinned-text execution from the exact repo cwd
repo="$(pwd -P)"
test "$repo" = /home/ubuntu/ferry.fyi
node=/home/ubuntu/n/bin/node
bwrap=/usr/bin/bwrap
p2=.omx/performance/backend/rust-rewrite-20261113/p2
closure="$p2/operations-v5-node-case-static-closure-v1.json"
preflight="$p2/operations-v5-node-case-adoption-preflight-v1.json"
source_runner=rust/tools/check_node_case_v5_closure.bash

# pin the installed executables and every authority input before reading them
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" \
  aa84bd0a880e62e40235b136e7d39551b71d6e6423647f942f0463b000bbf7b2 "$source_runner" \
  69655371b2fc8d3aa7f24366470c795df0f09af375739a2310d5a786b4f40789 "$closure" \
  608fecc26f1b868a310810868d12ba09154519bf82faaa1e36171be74f6634ed "$preflight" |
  sha256sum --check --status
test "$($node --version)" = v24.16.0
test "$(stat -f -c '%T' /dev/shm)" = tmpfs
test "$(df --output=avail -B1 /dev/shm | tail -1)" -gt 134217728

scratch="$(mktemp -d /dev/shm/ferry-v5-adopted.XXXXXXXX)"
trap 'find "$scratch" -depth -delete' EXIT
inner="$scratch/inner.bash"
snapshot="$scratch/adopted-identities.json"
result="$scratch/verification.json"

# extract the one pinned heredoc body without copying its test program here
/usr/bin/python3 -I -B - "$source_runner" "$inner" <<'PY'
from hashlib import sha256
import os
from pathlib import Path
import stat
import sys

source_path = Path(sys.argv[1])
target = Path(sys.argv[2])
with source_path.open("rb") as handle:
    info = os.fstat(handle.fileno())
    assert stat.S_ISREG(info.st_mode) and info.st_nlink == 1
    assert 0 < info.st_size <= 32_768
    source = handle.read(info.st_size + 1)
assert len(source) == info.st_size
assert sha256(source).hexdigest() == "aa84bd0a880e62e40235b136e7d39551b71d6e6423647f942f0463b000bbf7b2"
start = b'-- /usr/bin/bash -Eeus -o pipefail -- "$node" <<\'INNER\'\n'
end = b'\nINNER\n'
assert source.count(start) == 1
assert source.endswith(end)
body = source.split(start, 1)[1][:-len(end)] + b"\n"
assert 0 < len(body) <= 65_536
assert sha256(body).hexdigest() == "68eee2cbb9310fe945884710b67f994a7a32e530944611aedf7358ff53503fc4"
with target.open("xb") as handle:
    handle.write(body)
PY

identity_python='import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import stat
import sys

repo, closure_path, preflight_path, snapshot_path, phase = sys.argv[1:]
closure_bytes = Path(closure_path).read_bytes()
preflight_bytes = Path(preflight_path).read_bytes()
assert hashlib.sha256(closure_bytes).hexdigest() == "69655371b2fc8d3aa7f24366470c795df0f09af375739a2310d5a786b4f40789"
assert hashlib.sha256(preflight_bytes).hexdigest() == "608fecc26f1b868a310810868d12ba09154519bf82faaa1e36171be74f6634ed"
closure = json.loads(closure_bytes)
preflight = json.loads(preflight_bytes)
assert closure["manifestVersion"] == preflight["manifest"] == "p2-b5c6de11bb71ad7edc7a8bbfd8eef7e3eb95859edcc89d2406a5c3d7ae76b6da"
assert preflight["schema"] == "ferry-p2-v5-static-adoption-preflight-v1"
assert preflight["authority"] is False and preflight["canonical_adopted"] is False
assert preflight["full_toolchain_or_runtime_admitted"] is False
assert preflight["closure_receipt_sha256"] == hashlib.sha256(closure_bytes).hexdigest()
assert preflight["test_runner_sha256"] == "aa84bd0a880e62e40235b136e7d39551b71d6e6423647f942f0463b000bbf7b2"
assert preflight["counts"] == {"add": 2, "keep": 8, "replace": 13}
preimages = preflight["preimages"]
assert len(preimages) == 23
assert sum(value["disposition"] == "add" for value in preimages.values()) == 2
assert sum(value["disposition"] == "keep" for value in preimages.values()) == 8
assert sum(value["disposition"] == "replace" for value in preimages.values()) == 13
expected_outputs = {
    path: value["candidate"]
    for path, value in preimages.items()
    if value["candidate"] is not None
}
assert closure["outputs"] == expected_outputs

def read_identity(root_fd, relative, expected):
    # descend without following any checkout symlink
    parts = PurePosixPath(relative).parts
    assert parts and not PurePosixPath(relative).is_absolute()
    assert all(part not in {"", ".", ".."} for part in parts)
    directory = os.dup(root_fd)
    try:
        # open every parent as a real directory beneath the checkout root
        for part in parts[:-1]:
            next_directory = os.open(
                part,
                os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW,
                dir_fd=directory,
            )
            os.close(directory)
            directory = next_directory
        descriptor = os.open(parts[-1], os.O_RDONLY | os.O_NOFOLLOW, dir_fd=directory)
        try:
            info = os.fstat(descriptor)
            assert stat.S_ISREG(info.st_mode) and info.st_nlink == 1, relative
            assert stat.S_IMODE(info.st_mode) == expected["mode"], relative
            assert info.st_size == expected["bytes"], relative
            digest = hashlib.sha256()
            size = 0
            remaining = expected["bytes"] + 1
            # hash no more than the pinned byte count plus one mismatch byte
            while remaining:
                block = os.read(descriptor, min(1_048_576, remaining))
                # stop at the regular file boundary
                if not block:
                    break
                size += len(block)
                remaining -= len(block)
                digest.update(block)
            assert size == expected["bytes"], relative
            assert digest.hexdigest() == expected["sha256"], relative
            return {
                "device": info.st_dev,
                "inode": info.st_ino,
                "bytes": size,
                "mode": stat.S_IMODE(info.st_mode),
                "links": info.st_nlink,
                "uid": info.st_uid,
                "gid": info.st_gid,
                "mtime_ns": info.st_mtime_ns,
                "ctime_ns": info.st_ctime_ns,
                "sha256": digest.hexdigest(),
            }
        finally:
            os.close(descriptor)
    finally:
        os.close(directory)

root_fd = os.open(repo, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
try:
    identities = {}
    # verify every path named by the pinned 23-path preflight
    for relative, value in sorted(preimages.items()):
        final_record = (
            value["candidate"]
            if value["candidate"] is not None
            else value["before"]
        )
        assert final_record is not None
        expected = dict(final_record)
        expected["mode"] = (
            0o600
            if value["before"] is None
            else int(value["before"]["mode"], 8)
        )
        identities[relative] = read_identity(root_fd, relative, expected)
finally:
    os.close(root_fd)

snapshot = Path(snapshot_path)
# separate the initial record from the mandatory post-run comparison
if phase == "before":
    # create the immutable comparison record only after all 23 paths match
    with snapshot.open("x", encoding="utf8") as handle:
        json.dump(identities, handle, sort_keys=True, separators=(",", ":"))
        handle.write("\n")
elif phase == "after":
    # reject replacement or mutation during the isolated verification
    assert json.loads(snapshot.read_bytes()) == identities
else:
    raise AssertionError(phase)
'

# require all 23 adopted files to match the pinned final identities before mounting
/usr/bin/python3 -I -B -c "$identity_python" \
  "$repo" "$closure" "$preflight" "$snapshot" before

mounts=()
# expose only the adopted static checkout inputs as read-only mounts
for entry in package.json tsconfig.json vitest.config.ts eslint.config.js .prettierrc \
  client server shared tests scripts docs/backend-inventory .omx/plans/rust-backend/adr.md; do
  mounts+=(--ro-bind "$repo/$entry" "/fixture/$entry")
done

# keep exactly the two unrelated coastline files out of the source-only fixture
test "$(find server/data -mindepth 1 -maxdepth 1 -type f -printf '%f\n' | sort)" = \
  $'noaa-enc-harbour-puget-sound.json\nnoaa-enc-harbour-puget-sound.metadata.json'
test "$(find server/data -mindepth 1 -maxdepth 1 ! -type f -printf x)" = ""
mkdir "$scratch/empty-data"
mounts+=(--ro-bind "$scratch/empty-data" /fixture/server/data)

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
status=0
# run the exact extracted body with the detached runner limits and namespaces
/usr/bin/env -i /usr/bin/timeout 180s /usr/bin/prlimit --core=0 --fsize=8388608 --nofile=256 -- \
  /usr/bin/setpriv --no-new-privs "$bwrap" \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 8388608 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --proc /proc --dev /dev --size 100663296 --tmpfs /tmp --chdir /fixture \
  --ro-bind "$node" "$node" --ro-bind "$repo/node_modules" /fixture/node_modules \
  --size 4194304 --tmpfs /fixture/node_modules/.vite-temp "${mounts[@]}" \
  --ro-bind "$closure" /fixture-receipt.json --ro-bind "$inner" /inner.bash \
  --setenv PATH /usr/bin:/bin --setenv LC_ALL C --setenv TZ UTC --setenv HOME /tmp --setenv TMPDIR /tmp \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 --setenv NO_COLOR 1 \
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" \
  -- /usr/bin/bash -Eeu -o pipefail -c \
  'exec /usr/bin/bash -Eeus -o pipefail -- "$@" < /inner.bash' adopted-inner "$node" \
  >"$result" || status=$?

# prove all 23 checkout identities remained unchanged even when the inner run failed
/usr/bin/python3 -I -B -c "$identity_python" \
  "$repo" "$closure" "$preflight" "$snapshot" after
# suppress the result unless the exact inner test program succeeded
if ((status != 0)); then
  exit "$status"
fi

# release only the exact one-line compact JSON produced by the verified inner body
/usr/bin/python3 -I -B - "$result" "$closure" <<'PY'
import hashlib
import json
from pathlib import Path
import sys

raw = Path(sys.argv[1]).read_bytes()
expected_raw = Path(sys.argv[2]).read_bytes()
assert 0 < len(raw) <= 1_048_576
assert raw.endswith(b"\n") and b"\n" not in raw[:-1]
assert hashlib.sha256(expected_raw).hexdigest() == (
    "69655371b2fc8d3aa7f24366470c795df0f09af375739a2310d5a786b4f40789"
)
assert json.loads(raw) == json.loads(expected_raw)
PY
cat -- "$result"
