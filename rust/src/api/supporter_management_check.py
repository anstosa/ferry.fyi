#!/usr/bin/env python3
"""Verify held Supporter billing management against its current Node owners."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
PERSISTENCE = ROOT / "rust/src/persistence"
SOURCE = API / "supporter_management.rs"
ADMISSION = PERSISTENCE / "supporter_management_admission.rs"
TESTS = API / "supporter_management_tests.rs"
ORACLE = API / "supporter_management_node_oracle.cjs"
NODE = Path("/home/ubuntu/n/bin/node")
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
SOURCE_OWNERS = (
    ROOT / "server/controllers/api/supporter.ts",
    ROOT / "server/lib/supporter.ts",
    ROOT / "server/lib/revenueCat.ts",
    ROOT / "server/lib/httpApiPolicy.ts",
    ROOT / "server/lib/httpCachePolicy.ts",
    ROOT / "server/models/ProviderActionWindow.ts",
    ROOT / "server/migrations/20260823000100-create-supporter-billing.js",
)
SOURCE_HASHES = {
    SOURCE_OWNERS[
        0
    ]: "dee0219a9ec8b48f18ab4af1e095dda590b33edaacdedacb49248a8ca200fdcb",
    SOURCE_OWNERS[
        1
    ]: "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    SOURCE_OWNERS[
        2
    ]: "42dc6745d26572594d8a98fbd5678749270d748f32d6cbb8241d1f1087f61bdc",
    SOURCE_OWNERS[
        3
    ]: "f4f22e41f6f2bc8429f2d745108772bfddb873d2a2125531bf425b3af65d8419",
    SOURCE_OWNERS[
        4
    ]: "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
    SOURCE_OWNERS[
        5
    ]: "5191b4a9aae8713c888065018c94921c2098e4218a5c47f8cf7a9be8927a2cac",
    SOURCE_OWNERS[
        6
    ]: "d8ce97a7f35a24be3e8ede5ba74abee885f223803483a8faf0a0028d03544f55",
}
IMPLEMENTATION_HASHES = {
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
}
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}


def digest(path: Path) -> str:
    """Hash one exact checker input."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def verify_tools() -> None:
    """Reject changed compiler and isolation inputs before use."""
    # bind every executable used by the isolated verifier
    for path, expected in TOOL_HASHES.items():
        if digest(path) != expected:
            raise RuntimeError(f"unrecognized Supporter management tool: {path}")
    # bind every current TypeScript and schema behavior owner used by the oracle
    for path, expected in SOURCE_HASHES.items():
        if digest(path) != expected:
            raise RuntimeError(f"changed Supporter management source owner: {path}")
    for path, expected in IMPLEMENTATION_HASHES.items():
        if digest(path) != expected:
            raise RuntimeError(f"changed Supporter management implementation: {path}")


def run(*command: object) -> str:
    """Run one bounded command with a cleared environment."""
    return subprocess.check_output(
        [str(part) for part in command],
        cwd=ROOT,
        env={
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "PATH": "/usr/bin:/bin",
            "PYTHONDONTWRITEBYTECODE": "1",
            "TMPDIR": "/dev/shm",
            "TZ": "UTC",
        },
        stderr=subprocess.STDOUT,
        text=True,
    )


def check() -> None:
    """Run the actual-source oracle and both Rust code-generation profiles."""
    verify_tools()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, ADMISSION, TESTS)
    run(NODE, "--check", ORACLE)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    oracle_lines = run(NODE, ORACLE).rstrip("\n").split("\n")
    categories = [line.split("\t", 1)[0] for line in oracle_lines]
    if categories.count("route") != 3:
        raise RuntimeError(f"controller oracle drifted: {oracle_lines!r}")
    if categories.count("admission") != 1 or categories.count("service") != 4:
        raise RuntimeError(f"service oracle drifted: {oracle_lines!r}")
    if categories.count("provider") != 3 or categories.count("api-error") != 6:
        raise RuntimeError(f"provider oracle drifted: {oracle_lines!r}")
    if categories.count("trim") != 2 or categories.count("wrapped-rate") != 1:
        raise RuntimeError(f"trim/wrapper oracle drifted: {oracle_lines!r}")
    if len(oracle_lines) != 20:
        raise RuntimeError(f"unexpected source oracle size: {oracle_lines!r}")
    joined = "\n".join(oracle_lines)
    for evidence in (
        "route\tsuccess\t200\tno-store\tnoindex, noarchive, nofollow\t-",
        "route\trate\t429\tno-store\tnoindex, noarchive, nofollow\t45",
        '[["auth0|supporter","unknown"]]',
        "admission\t45\tv1:6410217dbd46d12bf714d156a0067c061eedcae4abc0d765c3f37c70e9b54693",
        "service\tselected\thttps://billing.example.invalid/manage",
        "provider:subscription-null-end",
        "provider\tfallback\thttps://billing.example.invalid/two",
        "api-error\t400\t400\tinvalid_request\tno-store\tnoindex, noarchive",
        "api-error\t401\t401\tunauthorized\tno-store\tnoindex, noarchive",
        "api-error\t404\t500\tinternal_error\tno-store\tnoindex, noarchive",
        "wrapped-rate\t429\trate_limited\tno-store\tnoindex, noarchive",
        'trim\tnel\tfalse\t"\u0085project\u0085"',
        'trim\tbom\ttrue\t"project"',
        "fetch:https://api.revenuecat.com/v2/projects/project%20%2F%20one/subscriptions/subscription%20%2F%20one/authenticated_management_url",
    ):
        if evidence not in joined:
            raise RuntimeError(f"missing source evidence: {evidence}")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-management-"
    ) as directory:
        scratch = Path(directory)
        common = ("--edition=2024", "--test", "-Dwarnings", TESTS)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "supporter-management.rmeta",
        )
        # require identical behavior under debug and optimized code generation
        for profile in ("0", "3"):
            binary = scratch / f"supporter-management-{profile}"
            run(
                RUST / "rustc",
                *common,
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            output = run(binary, "--test-threads=1")
            if "test result: ok. 16 passed; 0 failed" not in output:
                raise RuntimeError(output)
    owner_hashes = ", ".join(
        f"{path.name}={digest(path)[:12]}" for path in SOURCE_OWNERS
    )
    print(
        "Supporter management: 20 actual Node source observations and 16 Rust tests "
        f"passed in debug and optimized profiles; owners {owner_hashes}"
    )


if __name__ == "__main__":
    verify_tools()
    isolation = [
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
        "HOME=/nonexistent",
        "LC_ALL=C",
        "PATH=/usr/bin:/bin",
        "PYTHONDONTWRITEBYTECODE=1",
        "TMPDIR=/dev/shm",
        "TZ=UTC",
        "/usr/bin/python3",
        "-I",
        "-c",
        "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
        str(Path(__file__).resolve()),
    ]
    subprocess.run(isolation, check=True, env=os.environ.copy())
    verify_tools()
