#!/usr/bin/env python3
"""Compare file response plans with the current router and installed Node sender."""

import hashlib
import pathlib
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
RUST_ORACLE = "rust/src/http/static_file_response_oracle.rs"
NODE_ORACLE = "rust/src/http/static_file_node_oracle.cjs"
LOOKUP_RUST_ORACLE = "rust/src/http/static_asset_lookup_oracle.rs"
LOOKUP_NODE_ORACLE = "rust/src/http/static_asset_lookup_node_oracle.cjs"
REDIRECT_RUST_ORACLE = "rust/src/http/static_index_redirect_oracle.rs"
REDIRECT_NODE_ORACLE = "rust/src/http/static_index_redirect_node_oracle.cjs"
POLICY_RUST_ORACLE = "rust/src/http/static_policy_documents_oracle.rs"
POLICY_NODE_ORACLE = "rust/src/http/static_policy_documents_node_oracle.cjs"
SITEMAP_RUST_ORACLE = "rust/src/http/static_sitemap_oracle.rs"
SITEMAP_NODE_ORACLE = "rust/src/http/static_sitemap_node_oracle.cjs"
BROWSER_RUST_ORACLE = "rust/src/http/browser_ssr_response_oracle.rs"
BROWSER_NODE_ORACLE = "rust/src/http/browser_ssr_response_node_oracle.cjs"
BROWSER_ADMISSION_TESTS = "rust/src/http/browser_ssr_admission_tests.rs"
RENDER_REQUEST_ORACLE = "rust/src/ssr/render_request_oracle.rs"
RENDER_REQUEST_NODE = "rust/src/ssr/render_request_node_oracle.cjs"
MIME_GENERATOR = "rust/tools/generate-static-mime.mjs"
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
ISOLATE = ["/usr/bin/unshare", "--user", "--map-current-user", "--net", "--pid", "--fork"]
CLEAN_ENV = {
    "PATH": f"{RUST}:/usr/bin:/bin",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
}


def run(*arguments, isolated=False, capture=False, data=None):
    """Use exact local binaries and discard all inherited runtime configuration."""
    command = [str(argument) for argument in arguments]
    return subprocess.run(
        [*ISOLATE, *command] if isolated else command,
        cwd=ROOT,
        env=CLEAN_ENV,
        input=data,
        stdout=subprocess.PIPE if capture else None,
        check=True,
    ).stdout


def assert_equal(expected, actual):
    """Identify the mismatched synthetic row rather than hide a late difference."""
    if expected != actual:
        for left, right in zip(expected.splitlines(), actual.splitlines()):
            if left != right:
                column = next((i for i, (a, b) in enumerate(zip(left, right)) if a != b), min(len(left), len(right)))
                start = max(0, column - 70)
                end = column + 160
                label = left.split(b"\t", 1)[0]
                raise AssertionError(f"{label!r} at byte {column}: Node {left[start:end]!r} / Rust {right[start:end]!r}")
        raise AssertionError("static differential row count or terminator differs")


def main():
    """Run sender, callback, and Rust planner independently with no bound assets."""
    # require explicit opt-in to the retained renderer's bounded local child fixture
    match sys.argv[1:]:
        case []:
            admission_flags = []
        case ["--fixed-renderer-fixture"]:
            admission_flags = ["--cfg", "ferry_fixed_renderer_fixture"]
        case ["--renderer-fixtures"]:
            admission_flags = [
                "--cfg", "ferry_fixed_renderer_fixture",
                "--cfg", "ferry_home_renderer_fixture",
                "--cfg", "ferry_today_renderer_fixture",
            ]
        case _:
            raise SystemExit("usage: check-static-file-response.py [--fixed-renderer-fixture|--renderer-fixtures]")
    # refuse unreviewed executable replacement
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as handle:
            if hashlib.file_digest(handle, "sha256").hexdigest() != expected:
                raise RuntimeError(f"unrecognized {path.name}")
    run(NODE, MIME_GENERATOR, "--check", isolated=True)
    run(NODE, "rust/tools/generate-sitemap-contract.cjs", "--check", isolated=True)
    run(
        RUST / "rustfmt", "--edition", "2024", "--config", "skip_children=true", "--check",
        "rust/src/http/static_file_response.rs",
        "rust/src/http/browser_ssr_response.rs",
        "rust/src/http/browser_navigation.rs",
        "rust/src/http/browser_navigation_tests.rs",
        "rust/src/http/browser_navigation_wait.rs",
        "rust/src/http/buffered_response.rs",
        "rust/src/http/response_location.rs",
        "rust/src/http/static_asset_lookup.rs",
        "rust/src/http/static_dispatch.rs",
        "rust/src/http/static_dispatch_fixtures.rs",
        "rust/src/http/generated_static_mime.rs",
        "rust/src/http/static_index_redirect.rs",
        "rust/src/http/static_policy_documents.rs",
        "rust/src/http/static_policy_router.rs",
        "rust/src/http/static_discovery_endpoints.rs",
        "rust/src/http/static_llms_policy.rs",
        "rust/src/http/static_sitemap_policy.rs",
        "rust/src/http/http_entity_digest.rs",
        RUST_ORACLE,
        LOOKUP_RUST_ORACLE,
        REDIRECT_RUST_ORACLE,
        POLICY_RUST_ORACLE,
        SITEMAP_RUST_ORACLE,
        BROWSER_RUST_ORACLE,
        BROWSER_ADMISSION_TESTS,
        "rust/src/http/browser_document_runtime.rs",
        "rust/src/http/browser_document_runtime_tests.rs",
        "rust/src/http/browser_fixed_renderer_tests.rs",
        "rust/src/http/browser_home_renderer_tests.rs",
        "rust/src/http/browser_today_renderer_tests.rs",
        "rust/src/http/browser_ssr_admission.rs",
        "rust/src/ssr/admission.rs",
        "rust/src/ssr/canonical_resolver.rs",
        "rust/src/ssr/document_admission.rs",
        "rust/src/ssr/document_render.rs",
        "rust/src/ssr/pacific_projection.rs",
        "rust/src/ssr/render_request.rs",
        "rust/src/ssr/snapshot_fixed_loader.rs",
        "rust/src/ssr/snapshot_home_loader.rs",
        "rust/src/ssr/snapshot_public_loader.rs",
        "rust/src/ssr/snapshot_schedule_projection.rs",
        "rust/src/ssr/snapshot_terminal_projection.rs",
        "rust/src/ssr/snapshot_today.rs",
        "rust/src/ssr/snapshot_today_document.rs",
        "rust/src/ssr/snapshot_today_loader.rs",
        RENDER_REQUEST_ORACLE,
        "rust/src/ssr/snapshot_json.rs",
        "rust/src/ssr/snapshot_scalars.rs",
    )
    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-static-response-") as tmp:
        scratch = pathlib.Path(tmp)
        # link raw linux calls only for the explicitly selected renderer fixtures
        if admission_flags:
            kernel = scratch / "libferry_renderer_fixture_kernel.rlib"
            run(
                RUST / "rustc", "--edition=2024", "-D", "warnings", "--crate-type=rlib",
                "--crate-name=ferry_renderer_fixture_kernel",
                "rust/src/ssr/supervisor_fixture_kernel.rs", "-o", kernel, isolated=True,
            )
            admission_flags += [
                "--cfg", "ferry_renderer_linux_fixture",
                "--extern", f"ferry_renderer_fixture_kernel={kernel}",
            ]
        run(
            RUST / "clippy-driver", "--test", "--edition=2024", "-D", "warnings", *admission_flags,
            "--emit=metadata", BROWSER_ADMISSION_TESTS, "-o", scratch / "browser-admission.rmeta",
        )
        run(
            RUST / "rustc", "--test", "--edition=2024", "-D", "warnings", *admission_flags,
            BROWSER_ADMISSION_TESTS, "-o", scratch / "browser-admission",
        )
        run(scratch / "browser-admission", isolated=True)
        for label, rust_source, node_source in [
            ("file", RUST_ORACLE, NODE_ORACLE),
            ("asset lookup", LOOKUP_RUST_ORACLE, LOOKUP_NODE_ORACLE),
            ("index redirect", REDIRECT_RUST_ORACLE, REDIRECT_NODE_ORACLE),
            ("policy document", POLICY_RUST_ORACLE, POLICY_NODE_ORACLE),
            ("sitemap", SITEMAP_RUST_ORACLE, SITEMAP_NODE_ORACLE),
            ("SSR browser", BROWSER_RUST_ORACLE, BROWSER_NODE_ORACLE),
            ("SSR render request", RENDER_REQUEST_ORACLE, RENDER_REQUEST_NODE),
        ]:
            # compiler outputs from each independent fixture live only in this directory
            for name, flags in [("oracle", []), ("tests", ["--test"])]:
                run(
                    RUST / "clippy-driver", *flags, "--edition=2024", "-D", "warnings",
                    "--emit=metadata", rust_source, "-o", scratch / f"{name}.rmeta",
                )
                run(
                    RUST / "rustc", *flags, "--edition=2024", "-D", "warnings",
                    rust_source, "-o", scratch / name,
                )
            run(scratch / "tests", isolated=True)
            inputs = run(NODE, node_source, "--inputs", isolated=True, capture=True)
            expected = run(NODE, node_source, isolated=True, capture=True)
            actual = run(scratch / "oracle", isolated=True, capture=True, data=inputs)
            assert_equal(expected, actual)
            lines = actual.splitlines()
            if label == "policy document":
                dispatch = sum(line.startswith(b"dispatch-") for line in lines)
                print(f"static dispatch response parity: {dispatch} cases")
                print(f"static {label} response parity: {len(lines) - dispatch} cases")
            else:
                print(f"static {label} response parity: {len(lines)} cases")


if __name__ == "__main__":
    main()
