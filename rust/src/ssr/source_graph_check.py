#!/usr/bin/env python3
"""Compile the complete source-only SSR graph without launching the Node renderer."""

import json
import re
import subprocess
import tempfile
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SSR_SOURCE = ROOT / "rust/src/ssr/source_graph.rs"
INVENTORY = SSR_SOURCE.with_name("source_graph_inventory.json")
CONTRACT_SOURCE = ROOT / "rust/src/contract/source_graph.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
BWRAP = Path("/usr/bin/bwrap")


def run(*command: object) -> str:
    """Execute one local compiler or test command with deterministic inputs."""
    return subprocess.check_output(
        [str(part) for part in command],
        cwd=ROOT,
        text=True,
        stderr=subprocess.STDOUT,
        env={
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "PATH": "/usr/bin:/bin",
            "TMPDIR": "/dev/shm",
            "TZ": "UTC",
        },
    )


def verify_inventory(label: str, entries: list[str], approved: list[str]) -> None:
    """Reject omitted, substituted, or extra entries without hiding the delta."""
    actual = Counter(entries)
    expected = Counter(approved)
    # preserve multiplicity so a duplicate cannot replace a missing entry
    if actual != expected:
        added = ", ".join(sorted((actual - expected).elements())) or "(none)"
        missing = ", ".join(sorted((expected - actual).elements())) or "(none)"
        raise RuntimeError(
            f"unexpected SSR {label} inventory\n  added: {added}\n  missing: {missing}"
        )


def check() -> None:
    """Compile production and tests strictly, then run the exact tests in both profiles."""
    # compare compiler results to reviewed membership rather than refreshing pins implicitly
    inventory = json.loads(INVENTORY.read_text(encoding="utf-8"))
    library_sources = inventory["library_sources"]
    test_sources = [*library_sources, *inventory["test_only_sources"]]
    test_names = inventory["test_names"]
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ssr-source-"
    ) as directory:
        scratch = Path(directory)
        source = scratch / "root.rs"
        source.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = "{CONTRACT_SOURCE}"] pub mod contract;\n'
            f'#[path = "{SSR_SOURCE}"] pub mod ssr;\n',
            encoding="utf-8",
        )
        common = ("--edition=2024", "-Dwarnings", source)
        # keep test-only fixtures out of the plain library graph
        for mode, approved in (
            ("--crate-type=rlib", library_sources),
            ("--test", test_sources),
        ):
            dep_info = scratch / "graph.d"
            run(RUST / "rustc", *common, mode, f"--emit=dep-info={dep_info}")
            dependencies = (
                dep_info.read_text().splitlines()[0].split(": ", 1)[1].split()
            )
            # replace only this checker's ephemeral root identity
            normalized = [
                "<root.rs>"
                if Path(path).resolve() == source
                else str(Path(path).resolve().relative_to(ROOT))
                for path in dependencies
            ]
            verify_inventory(f"{mode} source", normalized, approved)
            run(
                RUST / "clippy-driver",
                *common,
                mode,
                "--emit=metadata",
                "-o",
                scratch / "graph.rmeta",
            )
        # check both library and exact registered cases under each codegen profile
        for profile in ("0", "3"):
            # require both the production library and exact test graph per code-generation profile
            run(
                RUST / "rustc",
                *common,
                "--crate-type=rlib",
                "-C",
                f"opt-level={profile}",
                "-o",
                scratch / "libgraph.rlib",
            )
            binary = scratch / "tests"
            run(
                RUST / "rustc",
                *common,
                "--test",
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            verify_inventory(
                f"O{profile} test",
                run(binary, "--list", "--format=terse").splitlines(),
                test_names,
            )
            output = run(binary, "--test-threads=1")
            result = re.search(
                r"test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
                output,
            )
            # reject ignored, filtered, unexecuted, or unexpectedly added cases
            if result is None or int(result[1]) != len(test_names):
                raise RuntimeError(output)
            print(f"SSR source graph opt-level={profile}: {result[1]} tests passed")


if __name__ == "__main__":
    # run with a read-only repository, no network, and lifecycle-bounded memory scratch
    try:
        output = run(
            BWRAP,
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
            ROOT,
            "--",
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        )
    except subprocess.CalledProcessError as error:
        # expose the compiler or inventory failure captured inside the sandbox
        raise SystemExit(error.output.rstrip()) from None
    print(output, end="")
