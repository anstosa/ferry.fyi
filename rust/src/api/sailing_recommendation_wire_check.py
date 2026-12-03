#!/usr/bin/env python3
"""verify complete recommendation response bytes against actual TypeScript offline."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
TOOL_HASHES = {
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
}
SOURCE_HASHES = {
    API
    / "generated_sailing_recommendation_request.rs": "00a612f8dba1ffccf12a5928e21754cd6947060231a0910d37f406b7691264cc",
    ROOT
    / "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    ROOT
    / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
}


def run(*command: object, home: Path) -> str:
    """run one command inside a networkless user namespace."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments],
        check=False,
        cwd=ROOT,
        env={
            "HOME": str(home),
            "LC_ALL": "C",
            "PATH": f"{RUST}:{NODE.parent}:/usr/bin:/bin",
            "TMPDIR": "/dev/shm",
        },
        capture_output=True,
        text=True,
    )
    # surface the first complete failing boundary
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def verify_hashes() -> None:
    """reject replaced tools, generated response types, or scalar authorities."""
    # every non-generated external input participates in the evidence boundary
    for path, expected in {**TOOL_HASHES, **SOURCE_HASHES}.items():
        with path.open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        # stop at the first unreviewed replacement
        if actual != expected:
            label = path.relative_to(ROOT) if path.is_relative_to(ROOT) else path
            raise RuntimeError(f"unrecognized or drifted {label}")


def passed_tests(output: str, profile: str) -> int:
    """read one nonempty successful Rust test count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # missing or empty output cannot prove the wire contract
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{profile} test summary missing or empty:\n{output}")
    return int(match.group(1))


def write_root(path: Path) -> None:
    """mount only the actual generated types, scalar writer, and wire module."""
    path.write_text(
        f'''#![forbid(unsafe_code)]
#![allow(dead_code)]
pub mod ssr {{
    #[path = "{ROOT / "rust/src/ssr/snapshot_scalars.rs"}"]
    pub mod snapshot_scalars;
}}
pub mod api {{
    pub mod sailing_recommendations {{
        #[path = "{API / "generated_sailing_recommendation_request.rs"}"]
        pub mod generated_request;
    }}
    #[path = "{API / "sailing_recommendation_wire.rs"}"]
    pub mod sailing_recommendation_wire;
}}
fn main() {{}}
''',
        encoding="utf-8",
    )


def main() -> None:
    """regenerate, lint, compile, and compare both Rust profiles to Node."""
    verify_hashes()
    generator = API / "generate-sailing-recommendation-wire.mjs"
    generator_test = API / "generate-sailing-recommendation-wire.test.mjs"
    oracle = API / "sailing_recommendation_wire_node_oracle.cjs"
    cases = API / "sailing_recommendation_wire_cases.tsv"
    node_cases = API / "sailing_recommendation_wire_node_cases.rs"
    rust_sources = (
        API / "generated_sailing_recommendation_wire_schema.rs",
        API / "sailing_recommendation_wire.rs",
        API / "sailing_recommendation_wire_tests.rs",
        node_cases,
    )
    javascript_sources = (generator, generator_test, oracle)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-sailing-wire-"
    ) as directory:
        scratch = Path(directory)
        root = scratch / "wire-root.rs"
        write_root(root)
        run(RUFF, "check", "--no-cache", __file__, home=scratch)
        run(RUFF, "format", "--no-cache", "--check", __file__, home=scratch)
        run(RUST / "rustfmt", "--edition=2024", "--check", *rust_sources, home=scratch)
        # prettier verifies executable generator and oracle syntax together
        run(
            NODE,
            ROOT / "node_modules/prettier/bin/prettier.cjs",
            "--check",
            *javascript_sources,
            home=scratch,
        )
        run(NODE, "--check", oracle, home=scratch)
        run(NODE, generator, "--check", home=scratch)
        generator_output = run(NODE, "--test", generator_test, home=scratch)
        # all six drift tests must execute rather than merely load
        if "pass 6" not in generator_output or "fail 0" not in generator_output:
            raise RuntimeError(f"generator test count changed:\n{generator_output}")
        actual_cases = run(NODE, oracle, home=scratch)
        # compare complete actual service JSON.stringify bytes
        if actual_cases != cases.read_text(encoding="utf-8"):
            raise RuntimeError("checked-in TypeScript wire cases are stale")
        generated_node_cases = scratch / "node-cases.rs"
        generated_node_cases.write_text(
            run(NODE, oracle, "--rust", home=scratch), encoding="utf-8"
        )
        run(RUST / "rustfmt", "--edition=2024", generated_node_cases, home=scratch)
        # typed Rust fixtures must be generated from the same actual service execution
        if generated_node_cases.read_text(encoding="utf-8") != node_cases.read_text(
            encoding="utf-8"
        ):
            raise RuntimeError("checked-in typed Node fixtures are stale")
        # lint production and test configurations independently
        for flags, name in (((), "production"), (("--test",), "tests")):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *flags,
                "-D",
                "warnings",
                "--emit=metadata",
                root,
                "-o",
                scratch / f"{name}.rmeta",
                home=scratch,
            )
        counts = []
        # prove byte parity is identical in debug and optimized profiles
        for level in ("0", "3"):
            binary = scratch / f"wire-tests-{level}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-D",
                "warnings",
                "-C",
                f"opt-level={level}",
                root,
                "-o",
                binary,
                home=scratch,
            )
            output = run(
                binary,
                "api::sailing_recommendation_wire::tests::",
                "--quiet",
                "--test-threads=1",
                home=scratch,
            )
            counts.append(passed_tests(output, f"wire opt-level={level}"))
        # profile disagreement invalidates deterministic byte evidence
        if counts != [7, 7]:
            raise RuntimeError(f"wire test count changed across profiles: {counts}")
    verify_hashes()
    print(
        "sailing recommendation wire: 5 actual TypeScript service/JSON.stringify "
        "cases and 7 typed Rust tests matched in debug and optimized profiles; "
        "6 compiler-generator drift tests; Clippy/rustfmt/Ruff/Prettier passed "
        "without network, provider, database, credential or runtime access"
    )


# run only as a direct checker command
if __name__ == "__main__":
    main()
