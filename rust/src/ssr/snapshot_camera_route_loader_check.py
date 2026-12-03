#!/usr/bin/python3
"""Compile and exercise the isolated camera route loader without network access."""

from __future__ import annotations

import hashlib
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[3]
SSR = ROOT / "rust/src/ssr"
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
BWRAP = pathlib.Path("/usr/bin/bwrap")
RUFF = pathlib.Path("/home/linuxbrew/.linuxbrew/bin/ruff")
ORACLE = SSR / "snapshot_live_camera_deferred_node_oracle.cjs"
TOOLS = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
SOURCE_PINS = {
    ROOT
    / "scripts/register-esbuild.js": "61e92b4b1cd1349db354ab296bbd09ecd284087a8e65c95cd3c4ff0cc21ab2b2",
    ROOT
    / "server/tsconfig.json": "7953867a760c7e0444329b30acdfca245dc19732be958a46004a8f7204392ca2",
    ROOT
    / "server/ssr/publicSnapshot.ts": "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    ROOT
    / "shared/contracts/ads.ts": "6c8b960ce6968f683c40d61fbd32182b78124215fba16b066ff19eec67e322bf",
    ROOT
    / "shared/contracts/ssr.ts": "bcf81bf4dc6f2d134559a120a967f14ae953d53e40660ea54e58c59c12324825",
    ROOT
    / "shared/data/route-terminal-ids.json": "b95e49daaf81e7ef2d3055a5e8e2fbff08f844b105a1ae36599fe612d6b42b43",
    ROOT
    / "shared/data/terminals.json": "65777a87484c493560585930175c1484f5ebfbe5202a7584403030f197b2a8b7",
    ROOT
    / "shared/lib/seo.ts": "d2f351afc2da80252faff615edeb5f42a3da2f91a925ac6796162f190d9194cd",
    ROOT
    / "shared/lib/ssrAdPlacement.ts": "4801f2df2b3081940162d41aeaa29bebddcfb9f85de5f8a9ec2b841f3d1bfd81",
    ROOT
    / "shared/lib/ssrCachePolicy.ts": "907d7b75140c3fd3698ad2dc9c7882f3afdbd8eeb4a338011a7ce8b1fc91779b",
    ROOT
    / "shared/lib/ssrQueryPolicy.ts": "8980314909a8bbf55a65ebc4e3264fedbe33b53bd1b231b70e9da7a5053d7343",
    ROOT
    / "shared/lib/ssrRouteMatch.ts": "dd3cce8d0ecdb84d162cd1c65423c40c7b5c3817608fad0cc4281aa4b90d9a9f",
    ROOT
    / "shared/lib/ssrRoutes.ts": "0012e42a6ed9a0bb3ce79ad9a20254496ed30e63547956497940be89e66d4e4f",
    ROOT
    / "shared/lib/ssrSailingDay.ts": "887c3c5db2cd3e0a2b84391c93ffad848af47bcb6a3c66975fb5849716ecdc0b",
    ROOT
    / "shared/lib/ssrValidation.ts": "c2bd5072843a6051a135e9acb78c5e4096404f8d3c8bfd83163d6d798eb3d6c7",
    ROOT
    / "node_modules/esbuild/lib/main.js": "61ec0ba144ff93f4bf0e96ad6fab6f430ede0aa13e27ace8063ed63ba416b3cd",
    ROOT
    / "node_modules/@esbuild/linux-x64/bin/esbuild": "e1698a3d5c6c0798fee4fd3b5cc816651f460c63d390a7a26ea4beb0b1884100",
    ROOT
    / "node_modules/html-to-text/lib/html-to-text.cjs": "8f7b99b99af36cf43da3546917f7d44b12c66746afd4c7cf717226c4a821aefa",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/tsconfig-paths/lib/register.js": "db9383642060a1e3337b38f6c054e81f97a526aac4c3c1a6b1f39e5be43516fe",
    ROOT
    / "node_modules/tsconfig-paths/lib/config-loader.js": "b5989b67d233c7807ce5739f1592b1d1332c4ed021529854fc8f2c47f64207df",
    ROOT
    / "node_modules/tsconfig-paths/lib/match-path-sync.js": "cc3ec470f4f70d3dd3195fdcfd12427f437eef5766a93b0b8e7a0e0320ffec9c",
    SSR
    / "snapshot_camera_route_loader.rs": "20de00e3967fa6efd75325d468e5fd2b62fe9191e69ae97659164629a3906d99",
    SSR
    / "snapshot_camera_route_loader_tests.rs": "028befbfcc3154826377563045d3b5fa76cd111a9cdf2814405a85c48b81ebb0",
    SSR
    / "snapshot_terminal_projection.rs": "14a8739315d5bf1d25bde880838fd1b048178b1c42eaad2b45ddb1702c3207f5",
    SSR
    / "snapshot_directional_schedule_loader.rs": "fb054392d4dfba28d378b227cad4d3cf5bf5711a0a251df3123fdc822ca42f9e",
    ORACLE: "77a7b62760fb0c952532dca084786537cfab7319b7ba66354f51e5cd157e70a4",
}

SOURCES = (
    ROOT / "server/ssr/publicSnapshot.ts",
    SSR / "canonical_resolver.rs",
    SSR / "snapshot_camera_route_loader.rs",
    SSR / "snapshot_camera_route_loader_tests.rs",
    ORACLE,
    SSR / "snapshot_camera_route.rs",
    SSR / "snapshot_camera_route_sources.rs",
    SSR / "snapshot_camera_frames_source.rs",
    SSR / "snapshot_json.rs",
    SSR / "snapshot_directional_off_catalog_mate_node_fixture.cjs",
)
OFF_CATALOG_FIXTURE = SSR / "snapshot_directional_off_catalog_mate_node_fixture.cjs"
OFF_CATALOG_FIXTURE_SHA256 = (
    "21b88f19bf58c61bd64b5d2367a084f5ef2f8c8328022a8a4d50de4dfa23781b"
)


# hash one pinned tool or source without loading its contents twice
def digest(path: pathlib.Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep the validation buffer bounded for installed binaries
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic local command and fail on any warning or test error
def run(command: list[str], environment: dict[str, str]) -> None:
    subprocess.run(command, cwd=ROOT, env=environment, check=True)


# pin compiler identity before accepting local evidence
for tool, expected in TOOLS.items():
    # stop rather than trusting a different local toolchain
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

# bind the final SEO ordering review to the shared actual TypeScript oracle
if digest(OFF_CATALOG_FIXTURE) != OFF_CATALOG_FIXTURE_SHA256:
    raise SystemExit("unexpected off-catalog mate fixture bytes")

# retain the reviewed actual source closure, not a substitute fixture
for source, expected in SOURCE_PINS.items():
    if digest(source) != expected:
        raise SystemExit(f"unexpected camera source bytes: {source}")

environment = {
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}
loader = SSR / "snapshot_camera_route_loader.rs"
tests = SSR / "snapshot_camera_route_loader_tests.rs"
loader_text = loader.read_text(encoding="utf-8")
# final mate SEO must remain after the joined frame and notice projection
if not (
    loader_text.rindex("project_camera_frames_source")
    < loader_text.index("validate_final_implicit_mate_slug(admitted, selected)?")
    < loader_text.rindex("produce_camera_route_snapshot")
):
    raise SystemExit("final camera SEO no longer follows all owned sources")
with tempfile.TemporaryDirectory(
    prefix="ferry-camera-loader.", dir="/dev/shm"
) as temporary:
    temp = pathlib.Path(temporary)
    run([str(RUFF), "check", "--no-cache", __file__], environment)
    run([str(RUFF), "format", "--check", "--no-cache", __file__], environment)
    run([str(NODE), "--check", str(ORACLE)], environment)
    sandbox = [
        str(BWRAP),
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
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        "/dev/shm",
        "--chdir",
        str(ROOT),
        "--",
        "/usr/bin/env",
        "-i",
        "PATH=/usr/bin:/bin",
        "HOME=/nonexistent",
        "LC_ALL=C",
        "NODE_DISABLE_COMPILE_CACHE=1",
        f"TS_NODE_PROJECT={ROOT / 'server/tsconfig.json'}",
        str(NODE),
        str(ROOT / "scripts/register-esbuild.js"),
        str(ORACLE),
    ]
    source = subprocess.check_output(sandbox, text=True, env=environment)
    if source != subprocess.check_output(sandbox, text=True, env=environment):
        raise SystemExit("unstable actual camera source trace")
    expected = tuple(
        line for line in source.splitlines() if line.startswith("DEFERRED_CAMERA_CASE ")
    )
    if len(expected) != 3:
        raise SystemExit("incomplete actual camera source cases")
    run(
        [
            str(RUST / "rustfmt"),
            "--edition",
            "2024",
            "--check",
            str(loader),
            str(tests),
        ],
        environment,
    )
    run(
        [
            str(RUST / "clippy-driver"),
            "--edition",
            "2024",
            "--test",
            "-D",
            "warnings",
            "--emit",
            "metadata",
            str(tests),
            "-o",
            str(temp / "loader.rmeta"),
        ],
        environment,
    )
    binaries = []
    # prove both ordinary and optimized state-machine behavior
    for name, optimization in (("debug", []), ("optimized", ["-O"])):
        binary = temp / f"tests-{name}"
        run(
            [
                str(RUST / "rustc"),
                "--edition",
                "2024",
                "--test",
                "-D",
                "warnings",
                *optimization,
                str(tests),
                "-o",
                str(binary),
            ],
            environment,
        )
        binaries.append(binary)
    # serialize captured trace rows inside a fresh network namespace
    for binary in binaries:
        output = subprocess.check_output(
            [
                "/usr/bin/timeout",
                "15s",
                "/usr/bin/setpriv",
                "--no-new-privs",
                "/usr/bin/unshare",
                "--user",
                "--map-current-user",
                "--net",
                "--pid",
                "--fork",
                str(binary),
                "--nocapture",
                "--test-threads=1",
            ],
            text=True,
            env=environment,
        )
        # discard deterministic harness prefixes around captured trace rows
        actual = tuple(
            line[line.index("DEFERRED_CAMERA_CASE ") :]
            for line in output.splitlines()
            if "DEFERRED_CAMERA_CASE " in line
        )
        if actual != expected or "58 passed; 0 failed" not in output:
            raise SystemExit(
                f"camera source trace mismatch: {actual!r} vs {expected!r}\n{output}"
            )
        print(output, end="")

print("actual camera source: 3 exact deferred camera rows matched")
print("camera route loader debug and optimized checks passed")
# record exact source evidence without mutating accepted dependencies
for source in SOURCES:
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
