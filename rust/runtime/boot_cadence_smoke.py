"""Verify the frozen Node job roster after projecting exact reviewed package changes."""

import hashlib
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FROZEN_PACKAGE_SHA256 = (
    "63726e9061154433a9a13b6a5066fe5ecfd9fa95b1d52c57dc5135b713d29a27"
)
RENDERER_APPEND = (
    " && NODE_ENV=production vite build --config server/vite.renderer.config.ts"
)
FROZEN_SSR_SCRIPTS = (
    b'    "test:e2e:ssr": "yarn build && yarn build:e2e:ssr && playwright test --config playwright.ssr.config.ts",\n'
    b'    "test:e2e:accessibility": "playwright test --config playwright.ssr.config.ts --grep @accessibility",\n'
)
TELEMETRY_OFF_SSR_SCRIPTS = (
    b'    "test:e2e:ssr": "node scripts/run-telemetry-off.mjs -- yarn test:e2e:ssr:artifacts",\n'
    b'    "test:e2e:ssr:artifacts": "yarn build && yarn build:e2e:ssr && playwright test --config playwright.ssr.config.ts",\n'
    b'    "test:e2e:accessibility": "node scripts/run-telemetry-off.mjs -- playwright test --config playwright.ssr.config.ts --grep @accessibility",\n'
)
FROZEN_PUSH_NEIGHBORS = (
    b'    "@capacitor/local-notifications": "^8.3.1",\n'
    b'    "@capacitor/share": "^8.0.3",\n'
)
REVIEWED_PUSH_DEPENDENCIES = (
    b'    "@capacitor/local-notifications": "^8.3.1",\n'
    b'    "@capacitor/push-notifications": "8.1.4",\n'
    b'    "@capacitor/share": "^8.0.3",\n'
)
NWS_BUILD_PREFIX = "yarn nws:check-geography && "
NWS_GEOGRAPHY_COMMAND = "node scripts/check-nws-geography.mjs"
NWS_GEOGRAPHY_SCRIPT = f'    "nws:check-geography": "{NWS_GEOGRAPHY_COMMAND}",\n'.encode()
WITNESS = ROOT / "tests/scripts/backend-job-eligibility.check.mjs"


def frozen_package(current: bytes) -> bytes:
    """Accept the frozen package and the exact reviewed package changes."""
    if hashlib.sha256(current).hexdigest() == FROZEN_PACKAGE_SHA256:
        return current
    suffix = RENDERER_APPEND.encode()
    if current.count(suffix) != 1:
        raise ValueError("unexpected package change in the frozen cadence input")
    projected = current.replace(suffix, b"")
    # reverse only the exact telemetry-off validation block added on production
    telemetry_off = projected.count(TELEMETRY_OFF_SSR_SCRIPTS) == 1
    if telemetry_off:
        projected = projected.replace(TELEMETRY_OFF_SSR_SCRIPTS, FROZEN_SSR_SCRIPTS)
    # reverse only the reviewed dependency between its original neighbors
    if projected.count(REVIEWED_PUSH_DEPENDENCIES) == 1:
        projected = projected.replace(REVIEWED_PUSH_DEPENDENCIES, FROZEN_PUSH_NEIGHBORS)
    # reverse only the reviewed weather check and its build prefix together
    nws_prefix = NWS_BUILD_PREFIX.encode()
    nws_check = projected.count(NWS_GEOGRAPHY_SCRIPT) == projected.count(nws_prefix) == 1
    if nws_check:
        projected = projected.replace(NWS_GEOGRAPHY_SCRIPT, b"").replace(nws_prefix, b"")
    if hashlib.sha256(projected).hexdigest() != FROZEN_PACKAGE_SHA256:
        raise ValueError("the package differs beyond the reviewed package changes")
    active = json.loads(current)["scripts"]
    original = json.loads(projected)["scripts"]
    expected = {
        **original,
        "build:server": original["build:server"] + RENDERER_APPEND,
    }
    # bind the reversible projection to the exact script keys, not arbitrary bytes
    if telemetry_off:
        expected.update({
            "test:e2e:ssr": "node scripts/run-telemetry-off.mjs -- yarn test:e2e:ssr:artifacts",
            "test:e2e:ssr:artifacts": original["test:e2e:ssr"],
            "test:e2e:accessibility": "node scripts/run-telemetry-off.mjs -- " + original["test:e2e:accessibility"],
        })
    # verify the weather scripts were attached to the approved keys
    if nws_check:
        expected.update({
            "build": NWS_BUILD_PREFIX + original["build"],
            "nws:check-geography": NWS_GEOGRAPHY_COMMAND,
        })
    if active != expected:
        raise ValueError("the reviewed script changes were attached elsewhere")
    return projected


def check() -> None:
    """Run the existing byte-pinned witness inside read-only egress containment."""
    bwrap = shutil.which("bwrap")
    node = shutil.which("node")
    if not bwrap or not node:
        raise RuntimeError("the cadence fixture requires bubblewrap and pinned Node")
    package = ROOT / "package.json"
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-frozen-cadence-"
    ) as folder:
        projected = Path(folder) / "package.json"
        projected.write_bytes(frozen_package(package.read_bytes()))
        proof = subprocess.run(
            [
                bwrap,
                "--unshare-net",
                "--unshare-pid",
                "--die-with-parent",
                "--ro-bind",
                "/",
                "/",
                "--dev",
                "/dev",
                "--proc",
                "/proc",
                "--ro-bind",
                projected,
                package,
                "--chdir",
                ROOT,
                os.fspath(Path(node).resolve()),
                WITNESS,
            ],
            env={"LC_ALL": "C", "PATH": "/usr/bin:/bin"},
            capture_output=True,
            text=True,
            check=True,
            timeout=30,
        )
        result = json.loads(proof.stdout)
        assert result["no_effects"] is True
        assert (result["schedules"], result["profiles"]) == (21, 32)
        print(
            "Frozen Node cadence witness: 21 registrations and 32 inert profiles passed"
        )


if __name__ == "__main__":
    check()
