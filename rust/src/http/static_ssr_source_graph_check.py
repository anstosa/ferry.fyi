#!/usr/bin/env python3
"""Compile the static, probe, lifecycle, and browser SSR source graph in isolation."""

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
CONTRACT_SOURCE = ROOT / "rust/src/contract/source_graph.rs"
DISCOVERY_SOURCE = ROOT / "rust/src/discovery/mod.rs"
HTTP_SOURCE = ROOT / "rust/src/http"
SSR_SOURCE = ROOT / "rust/src/ssr/source_graph.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
BWRAP = Path("/usr/bin/bwrap")
HTTP_MODULES = (
    "api_policy",
    "background",
    "body_policy",
    "browser_document_runtime",
    "browser_navigation",
    "browser_navigation_wait",
    "browser_ssr_admission",
    "browser_ssr_response",
    "buffered_response",
    "cache",
    "coordinated_readiness",
    "early_policy",
    "freshness",
    "http_date",
    "http_entity_digest",
    "ingress_dispatch",
    "ingress_probe_handoff",
    "js_safe_integer",
    "lifecycle",
    "probe_conditional",
    "probes",
    "rate_limit",
    "readiness",
    "response_location",
    "static_asset",
    "static_asset_lookup",
    "static_compression_policy",
    "static_discovery_endpoints",
    "static_dispatch",
    "static_file_response",
    "static_index_redirect",
    "static_llms_policy",
    "static_policy_documents",
    "static_policy_router",
    "static_range",
    "static_sitemap_policy",
)
HTTP_MODULE_INVENTORY = (
    36,
    "4107d0adf3a6fa55399bfb2166f282ed3894273997fe8eff080df955b6ad6671",
)
SOURCE_INVENTORIES = {
    "--crate-type=rlib": (
        137,
        "1b3d90be78b698b83e01dd8b1dfa7f22bfb47617aa03736c573a5d41fbe2face",
    ),
    "--test": (
        148,
        "a371a7952272621d6b594c0204431115a59d2dd4fbdaeec26a67b889ee089521",
    ),
}
TEST_INVENTORY = (
    89,
    "4ffa85f2f1a3cb3c82bdc6459eb45e8202f36f9408733beaa5d60008f13b810a",
)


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


def inventory(entries: list[str] | tuple[str, ...]) -> tuple[int, str]:
    """Return the count and order-independent digest of exact inventory entries."""
    digest = hashlib.sha256(("\n".join(sorted(entries)) + "\n").encode()).hexdigest()
    return len(entries), digest


def verify_inventory(
    entries: list[str] | tuple[str, ...], expected: tuple[int, str], label: str
) -> None:
    """Reject omitted or substituted modules, sources, and tests."""
    actual = inventory(entries)
    if actual != expected:
        raise RuntimeError(f"unexpected {label} inventory: {actual[0]} {actual[1]}")


def write_root(path: Path) -> None:
    """Write the ephemeral crate root that selects only the reviewed source modules."""
    declarations = [
        "#![forbid(unsafe_code)]",
        f'#[path = "{CONTRACT_SOURCE}"] pub mod contract;',
        f'#[path = "{SSR_SOURCE}"] pub mod ssr;',
        "pub use ssr::pacific_projection;",
        "pub mod http {",
    ]
    # declare each reviewed source at its canonical crate path
    for module in HTTP_MODULES:
        declarations.append(f'#[path = "{HTTP_SOURCE / f"{module}.rs"}"] pub mod {module};')
    declarations.extend(
        [
            "}",
            f'#[path = "{DISCOVERY_SOURCE}"] pub mod discovery;',
        ]
    )
    path.write_text("\n".join(declarations) + "\n", encoding="utf-8")


def check() -> None:
    """Compile strictly and run the exact isolated tests in both codegen profiles."""
    verify_inventory(HTTP_MODULES, HTTP_MODULE_INVENTORY, "HTTP module")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-static-ssr-source-"
    ) as directory:
        scratch = Path(directory)
        source = scratch / "root.rs"
        write_root(source)
        common = ("--edition=2024", "-Dwarnings", source)
        # prove both the production and test dependency closures
        for mode in ("--crate-type=rlib", "--test"):
            dep_info = scratch / "graph.d"
            run(RUST / "rustc", *common, mode, f"--emit=dep-info={dep_info}")
            dependencies = dep_info.read_text().splitlines()[0].split(": ", 1)[1].split()
            normalized = [
                "<root.rs>"
                if Path(path).resolve() == source
                else str(Path(path).resolve().relative_to(ROOT))
                for path in dependencies
            ]
            verify_inventory(normalized, SOURCE_INVENTORIES[mode], f"{mode} source")
            run(
                RUST / "clippy-driver",
                *common,
                mode,
                "--emit=metadata",
                "-o",
                scratch / "graph.rmeta",
            )
        # execute the identical graph under unoptimized and optimized code generation
        for profile in ("0", "3"):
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
                run(binary, "--list", "--format=terse").splitlines(),
                TEST_INVENTORY,
                "test",
            )
            output = run(binary, "--test-threads=1")
            result = re.search(
                r"test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
                output,
            )
            if result is None or int(result[1]) != TEST_INVENTORY[0]:
                raise RuntimeError(output)
            print(
                f"static/SSR source graph opt-level={profile}: {result[1]} tests passed"
            )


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
        # expose the strict compiler or inventory failure captured inside the sandbox
        raise SystemExit(error.output.rstrip()) from None
    print(output, end="")
