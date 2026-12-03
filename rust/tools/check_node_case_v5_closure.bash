#!/usr/bin/bash
# verify a detached static successor without staging a runtime checkout
set -Eeuo pipefail
umask 077
repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)"
cd -- "$repo"
node=/home/ubuntu/n/bin/node
bwrap=/usr/bin/bwrap
p2=.omx/performance/backend/rust-rewrite-20261113/p2
printf '%s  %s\n' \
  b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd "$node" \
  523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6 "$bwrap" |
  sha256sum --check --status
test "$(stat -f -c '%T' /dev/shm)" = tmpfs
test "$(df --output=avail -B1 /dev/shm | tail -1)" -gt 134217728
scratch="$(mktemp -d /dev/shm/ferry-v5-static.XXXXXXXX)"
trap 'find "$scratch" -depth -delete' EXIT

read_paths=(
  package.json tsconfig.json rust/tools node_modules scripts server shared
  client tests docs/backend-inventory .omx/plans/rust-backend/adr.md
  "$p2/operations-v4-canonical-static-current-v1.json"
  "$p2/operations-v5-node-case-preview-v2.json"
)
grants=()
# permit only static scan inputs and the installed development dependencies
for entry in "${read_paths[@]}"; do
  grants+=(--allow-fs-read="$repo/$entry")
done
stage_python='
from hashlib import sha256
import json
from pathlib import Path
import sys
limit = 8_388_608
root = Path(sys.argv[1])
packet = sys.stdin.buffer.read(limit + 1)
assert 0 < len(packet) <= limit
render = json.loads(packet)
receipt, sources = render["receipt"], render["sources"]
allowed = {
    "docs/backend-inventory/effects.json",
    "docs/backend-inventory/operation-coverage.json",
    "docs/backend-inventory/operations.md",
    "docs/backend-inventory/persistence-effects.md",
    "docs/backend-inventory/persistence.json",
    "docs/backend-inventory/shared-contract-inventory.json",
    "docs/backend-inventory/shared-contracts.md",
    "scripts/backend-operation-case-evidence.mjs",
    "scripts/inventory-backend-operations.mjs",
    "shared/contracts/backendOperations.ts",
    "tests/fixtures/backend-effects/reviewed-source-hashes.json",
    "tests/fixtures/backend-operations/inventory.json",
    "tests/fixtures/backend-operations/node-case-reviews.json",
    "tests/scripts/backend-job-eligibility.check.mjs",
    "tests/scripts/backend-operations-inventory.test.ts",
    "tests/shared/backend-operations.test.ts",
}
assert set(sources) == set(receipt["outputs"]) == allowed
assert receipt["authority"] is False and receipt["adoptedInputsUnchanged"] is True
total = 0
# retain only exact replacement bytes in the short-lived fixture mount
for relative, text in sources.items():
    raw = text.encode("utf8")
    total += len(raw)
    assert total <= limit
    assert receipt["outputs"][relative] == {"bytes": len(raw), "sha256": sha256(raw).hexdigest()}
    target = root / relative
    target.parent.mkdir(parents=True, exist_ok=True)
    with target.open("xb") as handle:
        handle.write(raw)
(root / "receipt.json").write_text(json.dumps(receipt, sort_keys=True) + "\n")
'
/usr/bin/env -i PATH=/usr/bin:/bin LC_ALL=C TZ=UTC NODE_DISABLE_COMPILE_CACHE=1 \
  /usr/bin/timeout 60s /usr/bin/prlimit --core=0 --nofile=256 -- \
  "$node" --max-old-space-size=512 --permission "${grants[@]}" \
  rust/tools/preview_node_case_v5_closure.mjs --packet |
  /usr/bin/python3 -I -B -c "$stage_python" "$scratch"

mounts=()
# expose the unchanged checkout inputs as read-only mounts
for entry in package.json tsconfig.json vitest.config.ts eslint.config.js .prettierrc client server shared tests \
  scripts/inventory-backend-effects.mjs scripts/inventory-shared-types.mjs \
  docs/backend-inventory .omx/plans/rust-backend/adr.md; do
  mounts+=(--ro-bind "$repo/$entry" "/fixture/$entry")
done
# keep the unrelated coastline data out of source-only mutation copies
test "$(find server/data -mindepth 1 -maxdepth 1 -type f -printf '%f\n' | sort)" = \
  $'noaa-enc-harbour-puget-sound.json\nnoaa-enc-harbour-puget-sound.metadata.json'
test "$(find server/data -mindepth 1 -maxdepth 1 ! -type f -printf x)" = ""
mkdir "$scratch/empty-data"
mounts+=(--ro-bind "$scratch/empty-data" /fixture/server/data)
# replace only the exact candidate files; the new review shares one staged directory
while IFS= read -r entry; do
  # mount both portable review and golden together at the existing directory
  if [[ "$entry" == tests/fixtures/backend-operations/* ]]; then
    continue
  fi
  mounts+=(--ro-bind "$scratch/$entry" "/fixture/$entry")
done < <(jq -r '.outputs|keys[]' "$scratch/receipt.json")
mounts+=(
  --ro-bind "$scratch/tests/fixtures/backend-operations" /fixture/tests/fixtures/backend-operations
  --ro-bind "$scratch/receipt.json" /fixture-receipt.json
)

host_net="$(stat -Lc '%d:%i' /proc/self/ns/net)"
host_pid="$(stat -Lc '%d:%i' /proc/self/ns/pid)"
/usr/bin/env -i /usr/bin/timeout 180s /usr/bin/prlimit --core=0 --fsize=8388608 --nofile=256 -- \
  /usr/bin/setpriv --no-new-privs "$bwrap" \
  --unshare-user --unshare-net --unshare-pid --unshare-ipc --unshare-uts \
  --die-with-parent --new-session --clearenv --size 8388608 --tmpfs / \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --proc /proc --dev /dev --size 100663296 --tmpfs /tmp --chdir /fixture \
  --ro-bind "$node" "$node" --ro-bind "$repo/node_modules" /fixture/node_modules \
  --size 4194304 --tmpfs /fixture/node_modules/.vite-temp "${mounts[@]}" \
  --setenv PATH /usr/bin:/bin --setenv LC_ALL C --setenv TZ UTC --setenv HOME /tmp --setenv TMPDIR /tmp \
  --setenv NODE_DISABLE_COMPILE_CACHE 1 --setenv NO_COLOR 1 \
  --setenv HOST_NET "$host_net" --setenv HOST_PID "$host_pid" \
  -- /usr/bin/bash -Eeus -o pipefail -- "$node" <<'INNER'
# require namespace isolation and no access to credentials, Docker or host mounts
test "$(stat -Lc '%d:%i' /proc/self/ns/net)" != "$HOST_NET"
test "$(stat -Lc '%d:%i' /proc/self/ns/pid)" != "$HOST_PID"
grep -Eq '^CapEff:[[:space:]]+0000000000000000$' /proc/self/status
grep -Eq '^NoNewPrivs:[[:space:]]+1$' /proc/self/status
test ! -e /home/ubuntu/.config -a ! -e /home/ubuntu/ferry.fyi -a ! -e /etc -a ! -e /mnt -a ! -e /run
test -z "${DATABASE_URL+x}"
node=$1
read_args=(--permission --allow-fs-read=/fixture)
# execute each actual static command against the same mounted candidate
"$node" "${read_args[@]}" scripts/inventory-backend-operations.mjs >&2
"$node" "${read_args[@]}" scripts/inventory-backend-effects.mjs --check --json >&2
"$node" "${read_args[@]}" scripts/inventory-shared-types.mjs --check >&2
"$node" "${read_args[@]}" tests/scripts/backend-job-eligibility.check.mjs >&2
"$node" "${read_args[@]}" --input-type=commonjs - <<'TYPECHECK'
const assert = require("node:assert/strict");
const ts = require("typescript");
const format = { getCurrentDirectory: () => process.cwd(),
  getCanonicalFileName: (file) => file, getNewLine: () => "\n" };
const options = ts.getParsedCommandLineOfConfigFile(
  "server/tsconfig.json",
  { noEmit: true, target: ts.ScriptTarget.ES2022, lib: ["lib.dom.d.ts", "lib.esnext.d.ts"] },
  { ...ts.sys, onUnRecoverableConfigFileDiagnostic: (error) => {
    throw Error(ts.formatDiagnostics([error], format));
  }}
);
const inputs = [
  "tests/scripts/backend-operations-inventory.test.ts",
  "tests/shared/backend-operations.test.ts",
  "tests/server/backend-effects-inventory.test.ts"
];
const diagnostics = [...options.errors, ...ts.getPreEmitDiagnostics(ts.createProgram(inputs, options.options))];
assert.equal(ts.formatDiagnostics(diagnostics, format), "");
process.stderr.write("detached contract and three suite roots: strict TypeScript passed\n");
TYPECHECK
"$node" node_modules/eslint/bin/eslint.js scripts/backend-operation-case-evidence.mjs \
  tests/scripts/backend-operations-inventory.test.ts tests/shared/backend-operations.test.ts >&2
"$node" node_modules/prettier/bin/prettier.cjs --check \
  tests/scripts/backend-operations-inventory.test.ts tests/shared/backend-operations.test.ts >&2
status=0
"$node" --max-old-space-size=512 node_modules/vitest/vitest.mjs run \
  --maxWorkers 1 --no-cache --reporter=json --outputFile=/tmp/vitest-results.json \
  tests/scripts/{backend-operations-inventory,backend-effects-inventory,shared-types-inventory}.test.ts \
  tests/shared/backend-operations.test.ts tests/server/backend-effects-inventory.test.ts >&2 || status=$?
"$node" --input-type=commonjs - <<'NODE'
const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { readdirSync, readFileSync } = require("node:fs");
const receipt = JSON.parse(readFileSync("/fixture-receipt.json", "utf8"));
const tests = JSON.parse(readFileSync("/tmp/vitest-results.json", "utf8"));
// show actionable suite failures before the disposable report is removed
if (!tests.success) {
  for (const report of tests.testResults) {
    if (report.message) process.stderr.write(`${report.name}: ${report.message.slice(0, 1800)}\n`);
    for (const result of report.assertionResults) {
      if (result.status !== "passed") {
        process.stderr.write(`${result.fullName}: ${result.failureMessages.join("\n").slice(0, 2400)}\n`);
      }
    }
  }
}
assert.equal(tests.success, true);
assert.equal(tests.testResults.length, 5);
assert.equal(tests.numTotalTests, tests.numPassedTests);
// reject any changed candidate source or leaked disposable fixture root
for (const [file, { sha256 }] of Object.entries(receipt.outputs)) {
  assert.equal(createHash("sha256").update(readFileSync(file)).digest("hex"), sha256, file);
}
assert.ok(!readdirSync("/tmp").some((file) => /^(?:backend-|ferry-shared-)/u.test(file)));
process.stdout.write(JSON.stringify({
  ...receipt,
  verification: { staticCommands: 4, suites: tests.testResults.length, tests: tests.numPassedTests,
    typecheckRoots: 3, focusedLintAndFormat: true, isolatedNetworkAndPid: true, candidateBytesUnchanged: true,
    temporaryFixtureRootsRemoved: true },
}) + "\n");
NODE
exit "$status"
INNER
