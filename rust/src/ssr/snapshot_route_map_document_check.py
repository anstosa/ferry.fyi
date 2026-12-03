#!/usr/bin/python3
"""Check exact complete route-map snapshot bytes without live I/O."""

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
MODULE = SSR / "snapshot_route_map_document.rs"
TESTS = SSR / "snapshot_route_map_document_tests.rs"
FIXTURE = SSR / "snapshot_route_map_document_node_fixture.cjs"
CHECKER = pathlib.Path(__file__)
ACTUAL_SOURCES = (
    ROOT / "server/ssr/publicSnapshot.ts",
    ROOT / "shared/lib/seo.ts",
    ROOT / "shared/lib/ssrRoutes.ts",
)
ACCEPTED_DEPENDENCIES = {
    SSR
    / "canonical_resolver.rs": "4691bfb5d2c923abe0923fed13c73d6cfe61d4f7e90bb370bae5af247414b875",
    SSR
    / "snapshot_route_map_vessels.rs": "856abc0b3a20cb6c95aa230e44bf92be9823cb8c6ce12896b43295a44604f3bc",
    SSR
    / "snapshot_terminal_projection.rs": "14a8739315d5bf1d25bde880838fd1b048178b1c42eaad2b45ddb1702c3207f5",
    SSR
    / "snapshot_home.rs": "a6bef9660f200494cf27c68ee6642e2946c2cff2cc84b50e00bdc687b2f99704",
}


# hash one executable or source in bounded chunks
def digest(path: pathlib.Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic command with the scrubbed environment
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


# refuse silently changed validation executables
for tool, expected in TOOLS.items():
    # every executable is part of the frozen checker authority
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

# refuse drift in accepted sibling writers and the two authorized visibility tokens
for source, expected in ACCEPTED_DEPENDENCIES.items():
    # dependency bytes must remain exact while this document is reviewed
    if digest(source) != expected:
        raise SystemExit(f"unexpected accepted dependency bytes: {source}")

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
    prefix="ferry-route-map-document.", dir="/dev/shm"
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
    # lint both the ordinary and test roots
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
    # compile both test profiles from identical source bytes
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
    # require the complete focused count in both compiler profiles
    for binary in binaries:
        result = run([*isolate, str(binary)], environment, capture=True)
        if "52 passed; 0 failed" not in result.stdout:
            raise SystemExit("route-map document test count changed")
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
        "SEO_FILE",
        str(ACTUAL_SOURCES[1]),
        "--setenv",
        "ROUTES_FILE",
        str(ACTUAL_SOURCES[2]),
        "--",
        str(NODE),
        str(FIXTURE),
    ]
    inputs = run([*sandbox, "--inputs"], environment, capture=True).stdout
    node = run([*sandbox, "--observe"], environment, capture=True).stdout
    rust = run([*isolate, str(oracle)], environment, data=inputs, capture=True).stdout
    # retain divergent evidence only in this unique temporary directory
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
        raise SystemExit("route-map complete snapshot bytes diverged")

print(
    "route-map document: 4 exact actual TypeScript snapshots matched; "
    "52 Rust tests passed in debug and optimized modes"
)
# report every reviewed input without mutating durable plan state
for source in (
    *ACTUAL_SOURCES,
    *ACCEPTED_DEPENDENCIES,
    MODULE,
    TESTS,
    FIXTURE,
    CHECKER,
):
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
