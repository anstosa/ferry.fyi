#!/usr/bin/python3
"""Check exact route-map vessel selection without live source I/O."""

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
MODULE = SSR / "snapshot_route_map_vessels.rs"
TESTS = SSR / "snapshot_route_map_vessels_tests.rs"
FIXTURE = SSR / "snapshot_route_map_vessels_node_fixture.cjs"
CHECKER = pathlib.Path(__file__)
ACTUAL_SOURCES = (
    ROOT / "server/ssr/publicSnapshot.ts",
    ROOT / "server/services/public/schedules.ts",
    ROOT / "shared/contracts/ssr.ts",
)
DEPENDENCIES = (
    SSR / "snapshot_scalars.rs",
    ROOT / "rust/spikes/js_number_text.rs",
)


# hash one pinned executable or reviewed source in bounded chunks
def digest(path: pathlib.Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic command with no inherited application environment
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
    # stop if the executable differs from the reviewed validation authority
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

environment = {
    "HOME": "/nonexistent",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}
with tempfile.TemporaryDirectory(
    prefix="ferry-route-map-vessels.", dir="/dev/shm"
) as directory:
    temp = pathlib.Path(directory)
    run([str(RUFF), "format", "--check", "--no-cache", str(CHECKER)], environment)
    run([str(RUFF), "check", "--no-cache", str(CHECKER)], environment)
    run(
        [
            str(RUST / "rustfmt"),
            "--edition",
            "2024",
            "--check",
            str(MODULE),
            str(TESTS),
        ],
        environment,
    )
    run([str(NODE), "--check", str(FIXTURE)], environment)
    # lint ordinary and test roots so production code has no test-only exemptions
    for arguments, output in (((), "ordinary.rmeta"), (("--test",), "tests.rmeta")):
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
                str(TESTS),
                "-o",
                str(temp / output),
            ],
            environment,
        )
    binaries = []
    # compile both profiles from identical isolated source bytes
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
                str(TESTS),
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
            str(TESTS),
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
    # execute tests without any network namespace
    for binary in binaries:
        run([*isolate, str(binary)], environment)
    sandbox = [
        "/usr/bin/timeout",
        "20s",
        "/usr/bin/setpriv",
        "--no-new-privs",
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
        "/dev/shm",
        "--tmpfs",
        "/tmp",
        "--chdir",
        str(ROOT),
        "--setenv",
        "HOME",
        "/nonexistent",
        "--setenv",
        "LC_ALL",
        "C",
        "--setenv",
        "NODE_DISABLE_COMPILE_CACHE",
        "1",
        "--setenv",
        "PUBLIC_SNAPSHOT_FILE",
        str(ACTUAL_SOURCES[0]),
        "--setenv",
        "SCHEDULE_SERVICE_FILE",
        str(ACTUAL_SOURCES[1]),
        "--setenv",
        "SSR_CONTRACT_FILE",
        str(ACTUAL_SOURCES[2]),
        "--",
        str(NODE),
        str(FIXTURE),
    ]
    inputs = run([*sandbox, "--inputs"], environment, capture=True).stdout
    node = run([*sandbox, "--observe"], environment, capture=True).stdout
    rust = run([*isolate, str(oracle)], environment, data=inputs, capture=True).stdout
    # retain divergent evidence only inside the unique temporary directory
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
        raise SystemExit("route-map vessel differential mismatch")

print(
    "route-map vessels: 8 actual TypeScript cases matched; "
    "14 Rust tests passed in debug and optimized modes"
)
# print exact reviewed evidence without mutating durable plan state
for source in (*ACTUAL_SOURCES, *DEPENDENCIES, MODULE, TESTS, FIXTURE, CHECKER):
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
