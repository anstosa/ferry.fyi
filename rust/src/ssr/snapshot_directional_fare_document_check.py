#!/usr/bin/python3
"""Compare exact directional fare document bytes without live I/O."""

from __future__ import annotations

import hashlib
import json
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[3]
SSR = ROOT / "rust/src/ssr"
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
BWRAP = pathlib.Path("/usr/bin/bwrap")
RUFF = pathlib.Path("/home/linuxbrew/.linuxbrew/bin/ruff")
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
SOURCES = (
    ROOT / "server/ssr/publicSnapshot.ts",
    ROOT / "shared/contracts/ads.ts",
    ROOT / "shared/contracts/ssr.ts",
    ROOT / "shared/lib/ssrAdPlacement.ts",
    ROOT / "shared/lib/seo.ts",
    ROOT / "shared/lib/ssrCachePolicy.ts",
    ROOT / "shared/lib/ssrRoutes.ts",
    ROOT / "shared/lib/ssrSailingDay.ts",
    ROOT / "rust/src/contract/generated_schedule.rs",
    SSR / "query_policy.rs",
    SSR / "snapshot_camera_route_sources.rs",
    SSR / "snapshot_today_document.rs",
    SSR / "snapshot_terminal_projection.rs",
    SSR / "snapshot_directional_fare_source.rs",
    SSR / "snapshot_directional_fare_document.rs",
    SSR / "snapshot_directional_fare_document_tests.rs",
    SSR / "snapshot_directional_fare_document_node_fixture.cjs",
    SSR / "snapshot_directional_fare_document_check.py",
)
CASES = (
    "terminal-dated-catalog",
    "terminal-undated-catalog-selectors",
    "terminal-dated-no-fare",
    "terminal-undated-policy",
    "mate-dated-catalog",
    "mate-undated-catalog-selectors",
    "mate-dated-no-fare",
    "mate-undated-policy",
)


# hash one pinned executable or source in bounded chunks
def digest(path: pathlib.Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic command with the scrubbed local environment
def run(
    command: list[str],
    environment: dict[str, str],
    *,
    data: str | None = None,
    capture: bool = False,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        command,
        cwd=ROOT,
        env=environment,
        input=data,
        text=True,
        capture_output=capture,
        check=True,
    )


# refuse silently changed compiler, linter or sandbox executables
for tool, expected in TOOLS.items():
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

environment = {
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
    "TZ": "America/Los_Angeles",
}
module = SSR / "snapshot_directional_fare_document.rs"
tests = SSR / "snapshot_directional_fare_document_tests.rs"
fixture = SSR / "snapshot_directional_fare_document_node_fixture.cjs"
checker = pathlib.Path(__file__)
with tempfile.TemporaryDirectory(
    prefix="ferry-directional-fare-document.", dir="/dev/shm"
) as directory:
    temp = pathlib.Path(directory)
    run([str(RUFF), "format", "--check", "--no-cache", str(checker)], environment)
    run([str(RUFF), "check", "--no-cache", str(checker)], environment)
    run([str(NODE), "--check", str(fixture)], environment)
    run(
        [
            str(RUST / "rustfmt"),
            "--edition",
            "2024",
            "--check",
            str(module),
            str(tests),
        ],
        environment,
    )
    # lint both the test and ordinary byte-oracle roots
    for arguments, output in (
        (("--test",), "tests.rmeta"),
        ((), "oracle.rmeta"),
    ):
        run(
            [
                str(RUST / "clippy-driver"),
                "--edition",
                "2024",
                *arguments,
                "-D",
                "warnings",
                "--emit",
                "metadata",
                str(tests),
                "-o",
                str(temp / output),
            ],
            environment,
        )
    binaries = []
    # compile both test profiles from identical production source bytes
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
    oracle = temp / "oracle"
    run(
        [
            str(RUST / "rustc"),
            "--edition",
            "2024",
            "-D",
            "warnings",
            str(tests),
            "-o",
            str(oracle),
        ],
        environment,
    )
    isolate = [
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
    ]
    # execute both profiles without network access
    for binary in binaries:
        run([*isolate, str(binary)], environment)
    sandbox = [
        "/usr/bin/timeout",
        "20s",
        "/usr/bin/setpriv",
        "--no-new-privs",
        str(BWRAP),
        "--unshare-user",
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--size",
        "1048576",
        "--tmpfs",
        "/",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--dev",
        "/dev",
        "--ro-bind",
        str(NODE),
        str(NODE),
        "--ro-bind",
        str(ROOT / "node_modules"),
        "/fixture/node_modules",
        "--ro-bind",
        str(ROOT / "server/ssr/publicSnapshot.ts"),
        "/fixture/publicSnapshot.ts",
        "--ro-bind",
        str(ROOT / "shared/contracts/ads.ts"),
        "/fixture/ads.ts",
        "--ro-bind",
        str(ROOT / "shared/contracts/ssr.ts"),
        "/fixture/ssr.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/ssrAdPlacement.ts"),
        "/fixture/ssrAdPlacement.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/seo.ts"),
        "/fixture/seo.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/ssrCachePolicy.ts"),
        "/fixture/ssrCachePolicy.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/ssrRoutes.ts"),
        "/fixture/ssrRoutes.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/ssrSailingDay.ts"),
        "/fixture/ssrSailingDay.ts",
        "--ro-bind",
        str(fixture),
        "/fixture/oracle.cjs",
        "--chdir",
        "/fixture",
        "--setenv",
        "LC_ALL",
        "C",
        "--setenv",
        "TZ",
        "America/Los_Angeles",
        "--setenv",
        "NODE_DISABLE_COMPILE_CACHE",
        "1",
        "--",
        str(NODE),
        "--max-old-space-size=128",
        "/fixture/oracle.cjs",
    ]
    inputs = run([*sandbox, "--inputs"], environment, capture=True).stdout
    expected_inputs = "".join(f"{case}\n" for case in CASES)
    # the inert fixture and checker must share one explicit case inventory
    if inputs != expected_inputs:
        raise SystemExit("directional fare document case inventory drifted")
    node = run([*sandbox, "--observe"], environment, capture=True).stdout
    rust = run([*isolate, str(oracle)], environment, data=inputs, capture=True).stdout
    # retain divergent evidence only inside this unique temporary directory
    if node != rust:
        (temp / "node.txt").write_text(node, encoding="utf-8")
        (temp / "rust.txt").write_text(rust, encoding="utf-8")
        subprocess.run(
            [
                "/usr/bin/diff",
                "-u",
                "--label",
                "node",
                "--label",
                "rust",
                str(temp / "node.txt"),
                str(temp / "rust.txt"),
            ],
            check=False,
        )
        raise SystemExit("directional fare document bytes diverged")
    lines = node.removesuffix("\n").split("\n")
    # require one complete structural snapshot for every directed case
    if len(lines) != len(CASES):
        raise SystemExit("directional fare document line count drifted")
    # parse every successful complete document independently of byte equality
    for line in lines:
        value = json.loads(line)
        if not isinstance(value, dict) or "sources" not in value:
            raise SystemExit("directional fare document structure drifted")

print(f"directional fare document bytes matched: {len(CASES)} cases")
# record exact source evidence without mutating accepted dependencies
for source in SOURCES:
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
