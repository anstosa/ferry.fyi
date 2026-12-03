#!/usr/bin/bash
# exercise the archive verifier with generated crates only
set -Eeuo pipefail
umask 077
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd -- "$here/../.." && pwd -P)"
brew=/home/linuxbrew/.linuxbrew
rust="$brew/Cellar/rust/1.97.1/bin"
plan="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/cargo-prepared-staging-plan-v1.json"
declarations="$repo/.omx/performance/backend/rust-rewrite-20261113/p3/cargo-prepared-license-declarations-v1.json"
printf '%s  %s\n' \
  fa1e0db00084edf1f63014e3205f69df717b1da8553f0c7ff5979c7d6eab5fcf "$rust/cargo" \
  dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23 "$rust/rustc" \
  a52b9f0dacc36120ca5eb5a8777bde508e968ed97a1777bb1ce9e1ff25d2e752 "$plan" \
  baf8db725686e3cca091680fe095b919b1f16a704c595fe2acb5385fd2f65d3c "$declarations" |
  sha256sum --check --status
host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
mounts=()
# expose only the source needed for the new offline suites
for item in audit_cargo_stage.py crate_archive_inventory.py audit_cargo_targets.py cargo_capture_custody.py \
  test_audit_cargo_stage.py test_crate_archive_inventory.py; do
  mounts+=(--ro-bind "$here/$item" "/fixture/$item")
done
/usr/bin/env -i /usr/bin/timeout 30s /usr/bin/prlimit --fsize=4194304 --cpu=20 --core=0 --nofile=128 -- \
  /usr/bin/setpriv --no-new-privs /usr/bin/bwrap \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 16777216 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --ro-bind "$brew" "$brew" --proc /proc --dev /dev --dir /dev/shm --dir /fixture --dir /scratch \
  "${mounts[@]}" --ro-bind "$plan" /fixture/candidate-plan.json \
  --ro-bind "$declarations" /fixture/candidate-declarations.json --chdir /fixture \
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" \
  --setenv PATH /usr/bin:/bin --setenv LC_ALL C --setenv TZ UTC \
  --setenv HOME /scratch/home --setenv CARGO_HOME /scratch/cache --setenv TMPDIR /scratch \
  --setenv RUSTC "$rust/rustc" --setenv FERRY_CARGO "$rust/cargo" \
  -- /usr/bin/bash -Eeus -o pipefail <<'INNER'
# verify isolation before using any fixture or tool
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home/ubuntu -a ! -e /etc -a ! -e /mnt -a ! -e /run
mkdir -p /scratch/home /scratch/crate/src /scratch/crate/legal /scratch/stage
unset HOST_NET HOST_PID
/usr/bin/python3.14 -S -B -m unittest test_audit_cargo_stage test_crate_archive_inventory
cat > /scratch/crate/Cargo.toml <<'TOML'
[package]
name = "stage-fixture"
version = "0.4.2"
edition = "2024"
description = "Ferry offline packaging fixture"
license-file = "legal/terms.txt"
TOML
printf '%s\n' '// inert library fixture' > /scratch/crate/src/lib.rs
printf '%s\n' 'inert notice fixture' > /scratch/crate/legal/terms.txt
# force the packager's long-path encoding as well as its ordinary headers
printf -v long_dir '%0103d' 0
mkdir "/scratch/crate/legal/$long_dir"
printf '%s\n' 'nested notice fixture' > "/scratch/crate/legal/$long_dir/NOTICE.txt"
# create a genuine package with no downloads, verification build or install
"$FERRY_CARGO" package --offline --allow-dirty --no-verify --manifest-path /scratch/crate/Cargo.toml
cp /scratch/crate/target/package/stage-fixture-0.4.2.crate /scratch/stage/
/usr/bin/python3.14 -S -B - <<'PY'
import gzip
import hashlib
import io
import json
import subprocess
import sys
import tarfile
from pathlib import Path

from audit_cargo_stage import declaration_inputs, plan_inputs

# parse only the pinned retained estimate, never its archive paths
published_plan = Path("/fixture/candidate-plan.json").read_bytes()
objects, prepared = plan_inputs(published_plan)
assert (len(objects), len(prepared)) == (281, 222)
assert sum(objects[key][1] for key in prepared) == 27_836_325
# bind the whole actual declaration input without inspecting any actual archive
published_declarations = declaration_inputs(
    Path("/fixture/candidate-declarations.json").read_bytes(), published_plan,
    hashlib.sha256(published_plan).hexdigest(), objects, prepared,
)
assert len(published_declarations) == 222
assert sum(row["license_class"] != "listed_license_option" for row in published_declarations.values()) == 17

name, version = "stage-fixture", "0.4.2"
path = Path("/scratch/stage/stage-fixture-0.4.2.crate")
body = path.read_bytes()
digest = hashlib.sha256(body).hexdigest()
identity = [[name, version]]
review = {
    "schema": "ferry-p3-cargo-prepared-staging-plan-v1",
    "admission_authorized": False,
    "build_performed": False,
    "source_verified": False,
    "objects": [[name, version, digest, len(body)]],
    "prepared": identity,
    "prepared_sha256": hashlib.sha256(json.dumps(identity).encode("ascii")).hexdigest(),
    "prepared_only": [],
    "not_prepared": [],
    "group_compressed_bytes": {
        "prepared_1": len(body),
        "prepared_only_0": 0,
        "not_prepared_0": 0,
    },
}
inputs = {
    "plan": json.dumps(review).encode(),
    "manifest": b'[package]\nname="fixture-root"\nversion="0.1.0"\n[features]\nproduction=[]\n',
    "lock": f'''version = 4
[[package]]
name = "fixture-root"
version = "0.1.0"
[[package]]
name = "{name}"
version = "{version}"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{digest}"
'''.encode(),
}
args = [sys.executable, "-S", "-B", "/fixture/audit_cargo_stage.py", "--stage", "/scratch/stage"]
# keep the synthetic root and its self-pinned fixture artifacts in private ram
for field, data in inputs.items():
    metadata = Path("/scratch") / field
    metadata.write_bytes(data)
    args.extend((f"--{field}", str(metadata), f"--{field}-sha256", hashlib.sha256(data).hexdigest()))
result = subprocess.check_output(args)
receipt = json.loads(result)
assert receipt["archive_checksums_verified"] is True
assert receipt["production_admission_authorized"] is False
assert receipt["compressed_bytes"] == len(body)
archive, = receipt["archives"]
assert archive["manifest"]["license_file"] == "legal/terms.txt"
assert archive["manifest"]["license_file_sha256"] == hashlib.sha256(b"inert notice fixture\n").hexdigest()
assert archive["notices"] == [{
    "path": f"legal/{'0' * 103}/NOTICE.txt",
    "bytes": len(b"nested notice fixture\n"),
    "sha256": hashlib.sha256(b"nested notice fixture\n").hexdigest(),
}]
# corroborate counts and logical lengths with the standard reader without extraction
raw = gzip.decompress(body)
with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as reference:
    members = reference.getmembers()
assert archive["uncompressed_bytes"] == len(raw)
assert archive["file_bytes"] == sum(entry.size for entry in members if entry.isfile())
assert archive["files"] == sum(entry.isfile() for entry in members)
assert archive["directories"] == sum(entry.isdir() for entry in members)
assert subprocess.check_output(args) == result
# compare the same genuine fixture against an independent synthetic declaration receipt
declaration = {
    "schema": "ferry-p3-cargo-prepared-license-declarations-v1",
    "source_license_verified": False,
    "admission_authorized": False,
    "archive_payload_acquired": False,
    "build_performed": False,
    "observation": {"inputs_sha256": {
        "cargo-prepared-staging-plan-v1.json": hashlib.sha256(inputs["plan"]).hexdigest()
    }},
    "records": [[name, version, digest, {
        "archive_bytes": len(body),
        "cohort": "fixture_displayed",
        "license": None,
        "license_class": "missing_declaration",
        "rust_version": None,
        "sparse_rust_version": None,
        "yanked": False,
    }]],
}
declaration_path = Path("/scratch/declarations.json")
declaration_raw = json.dumps(declaration).encode()
declaration_path.write_bytes(declaration_raw)
decl_pin = hashlib.sha256(declaration_raw).hexdigest()
joined = json.loads(subprocess.check_output([
    *args, "--declarations", str(declaration_path), "--declarations-sha256", decl_pin
]))
assert joined.pop("declared_metadata") == {
    "receipt_sha256": decl_pin,
    "matching_archives": 1,
    "license_declaration_holds": [[name, version, "missing_declaration"]],
}
assert joined == receipt and joined["license_review_complete"] is False
# refuse a newly pinned but nonmatching registry expression without printing a positive receipt
declaration["records"][0][3].update(license="MIT", license_class="listed_license_option")
declaration_raw = json.dumps(declaration).encode()
declaration_path.write_bytes(declaration_raw)
mismatch = subprocess.run([
    *args, "--declarations", str(declaration_path),
    "--declarations-sha256", hashlib.sha256(declaration_raw).hexdigest(),
], capture_output=True, check=False)
assert mismatch.returncode == 2 and not mismatch.stdout
assert mismatch.stderr == b"stage verification rejected: stage-fixture 0.4.2: packaged license declaration mismatch\n"
print("pinned plan: 281 lock objects, 222 prepared, 27,836,325 advertised compressed bytes")
print("Cargo 1.97.1 packaged fixture: exact checksum, tar inventory, declared license file, deterministic receipt")
print("declaration gate: 222 pinned rows with 17 holds; genuine fixture matches, mismatch refuses")
PY
INNER
