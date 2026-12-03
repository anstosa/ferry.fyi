"""Exercise exact pinned metadata-body bytes against generated tmpfs rows only."""

import hashlib
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

P2 = (
    Path(__file__).resolve().parents[2]
    / ".omx/performance/backend/rust-rewrite-20261113/p2"
)
V1 = "compiled-default-a0-parent-native-metadata-v1"
KERNEL = "compiled-default-a0-row56-kernel-fixture-v1/check_kernel_fixture.py"
REQUEST = "compiled-default-a0-launch-review-v1/held-parent-physical-request-v1.json"
PINS = {
    KERNEL: "bee5f839680233da700436063b247bb84e7dc3a88689b97050528fd369f34658",
    REQUEST: "70ba42b4461011b9d4c896562f75963c8486e6c9ebefefeada1d1a6559dc296e",
    f"{V1}/metadata_body.c": "8b87f1cc14acac92821ca4a8ed4ef6d909cb456808897684d8fc4c7bb3f9d66f",
    f"{V1}/native_metadata_wire.py": "8641ad05f049f41f37b782e1680c78228b08bc1d2dabe065c9ea80cb61a1b909",
    f"{V1}/render_metadata.py": "31a9e22bc2fb8133428952ebb35d00f920b4a55b06f032a0208bf877ff03fe9c",
    "compiled-default-a0-metadata-r0-review-v1/r0_metadata.c": "1404f6ba867f672633c10223a69510f41cafd645cc537da72d8f5ef0f0da3cc1",
    "compiled-default-a0-row56-diagnostic-v1/receipt.json": "2f15d6428eb0d321de2de89aa71b6fb1205f0f978c79d0d280934fc0ad1591df",
}
FIXTURE_ELF = "e90c867a2895fb92581994db199db1285feb59c6a5788fd813fc3c3933d0ee4f"
ENTRY_SOURCE = "27615f3df940bdb278c0665e327889e2499e8e6617fccc2cb81dffe71ba7a031"
ENTRY_ELF = "56bcc4bfc9d2af852698a3394d19cc4e4b2438c6291173a649717b8d165754ed"
KNOWN_RELATIVE = "../lib/x86_64-linux-gnu/ld-linux-x86-64.so.2"


def require(condition, message):
    """Stop without exposing metadata outside the fixed synthetic categories."""
    # partial execution never generates a positive receipt
    if not condition:
        raise ValueError(message)


def digest(raw):
    """Hash bounded local source and compiled fixture bytes."""
    return hashlib.sha256(raw).hexdigest()


def input_bytes(relative):
    """Check repository identity and content before consuming a reviewed input."""
    leaf = P2 / relative
    require(leaf.resolve(strict=True) == leaf, "fixture input is symlinked")
    require(leaf.is_file() and leaf.stat().st_size <= 100_000, "fixture input size")
    raw = leaf.read_bytes()
    require(digest(raw) == PINS[relative], "fixture input pin changed")
    return raw


def load_pinned(relative):
    """Interpret the exact pinned byte array, never a second filesystem read."""
    path = P2 / relative
    name = path.stem
    require(name not in sys.modules, "fixture module already loaded")
    spec = importlib.util.spec_from_file_location(name, path)
    require(spec is not None, "fixture module cannot be named")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    # execute only the preverified immutable buffer, avoiding a path reread
    exec(compile(input_bytes(relative), str(path), "exec"), vars(module))  # noqa: S102
    return module


def generate_tree(root, request):
    """Generate all regular rows as sparse files and only pinned synthetic links."""
    root.mkdir(mode=0o700)
    # neither pinned paths nor synthetic targets are ever opened outside this root
    for row in request["physical_rows"]:
        leaf = root / row["path"].removeprefix("/")
        leaf.parent.mkdir(parents=True, exist_ok=True)
        with leaf.open("xb") as output:
            output.truncate(row["exact_bytes"] or 73)
        os.utime(leaf, ns=(1_000_000_000, 1_000_000_000))
    # preserve alias ordering and force unknown targets to exist only as literals
    for row in request["alias_rows"]:
        leaf = root / row["path"].removeprefix("/")
        leaf.parent.mkdir(parents=True, exist_ok=True)
        leaf.symlink_to(row["expected_literal"] or "fixture-unresolved.so")


def wire_hold(status, row):
    """Compare against the exact narrow wire format and no private detail."""
    return f"H1|code={status}|row={row}|authority=0|ready=0|content=0\n".encode()


def observe(sandbox, root, image, entry, probe="", *, launch_drift=(), cwd="/"):
    """Use only the synthetic tree and two sealed static binaries at runtime."""
    image_fd = sandbox.image_fd(image)
    try:
        entry_fd = sandbox.image_fd(entry)
        try:
            command = (
                *sandbox.BASE,
                "--dir",
                "/tmp",
                "--ro-bind",
                str(root),
                "/tmp/r0-source",
                "--perms",
                "0500",
                "--file",
                str(image_fd),
                "/observer",
                "--perms",
                "0500",
                "--file",
                str(entry_fd),
                "/fixture-exec",
                "--chdir",
                cwd,
                *launch_drift,
                "--",
                "/fixture-exec",
                *((probe,) if probe else ()),
            )
            return subprocess.run(
                command,
                input=b"",
                capture_output=True,
                check=False,
                timeout=5,
                env=sandbox.ENV,
                pass_fds=(image_fd, entry_fd),
            )
        finally:
            os.close(entry_fd)
    finally:
        os.close(image_fd)


def run_cases(sandbox, decoder, image, entry, request_raw):
    """Isolate one real change to the known row while exercising the full body."""
    request = json.loads(request_raw)
    row = request["alias_rows"][1]
    require(row["path"] == "/usr/lib64/ld-linux-x86-64.so.2", "row 56 identity drift")
    known_absolute = row["expected_literal"]
    results = {}
    with tempfile.TemporaryDirectory(
        prefix="ferry-row56-full-body-", dir="/dev/shm"
    ) as temp:
        root = Path(temp) / "generated"
        generate_tree(root, request)
        result = observe(sandbox, root, image, entry)
        require(not result.stderr, "unexpected synthetic observer stderr")
        require(
            result.returncode == 0,
            f"synthetic fixed-literal control held: {result.returncode}",
        )
        receipt = decoder.decode(result.stdout, result.returncode, request_raw)
        require(
            (56, known_absolute) in receipt.alias_literals,
            "missing exact synthetic row 56",
        )
        results["absolute-control"] = 0
        leaf = root / row["path"].removeprefix("/")
        # exercise row 56 with the exact body; do not resolve any rival literal
        for label, literal in (
            ("source-inferred-relative", KNOWN_RELATIVE),
            ("other-unsafe-relative", "../../synthetic-other.so"),
            ("safe-but-different", "different-synthetic.so"),
        ):
            leaf.unlink()
            leaf.symlink_to(literal)
            result = observe(sandbox, root, image, entry)
            require(
                result.returncode == 33 and not result.stderr,
                "row 56 synthetic hold status",
            )
            require(result.stdout == wire_hold(33, 56), "row 56 synthetic hold wire")
            require(
                decoder.decode(result.stdout, result.returncode, request_raw)
                == decoder.Refusal(33, 56),
                "row 56 decoder hold",
            )
            results[label] = 33
        # original entry guard rejects caller controls before walking any row
        for label, probe in (("argument", "a"), ("environment", "e")):
            result = observe(sandbox, root, image, entry, probe)
            require(
                result.returncode == 20
                and result.stdout == wire_hold(20, 0)
                and not result.stderr,
                "metadata input guard drift",
            )
            results[label] = 20
        # the entry shim must not hide arbitrary launcher drift from the observer
        for label, options, cwd in (
            ("launcher-extra-environment", ("--setenv", "EXTRA_SYNTHETIC", "1"), "/"),
            ("launcher-wrong-pwd", (), "/tmp"),
            ("launcher-wrong-arg0", ("--argv0", "different-entry"), "/"),
        ):
            result = observe(sandbox, root, image, entry, launch_drift=options, cwd=cwd)
            require(
                result.returncode == 126 and not result.stdout and not result.stderr,
                f"entry launch refusal drift: {label} (exit {result.returncode})",
            )
            results[label] = 126
    return results


def main():
    """Compile the fixture profile only and report raw-free bounded results."""
    require(
        len(sys.argv) == 1
        and sys.flags.isolated
        and sys.flags.no_site
        and sys.flags.dont_write_bytecode,
        "isolated command required",
    )
    require(os.getuid() == 1000 and os.getgid() == 1000, "fixture operator identity")
    sandbox = load_pinned(KERNEL)
    renderer = load_pinned(f"{V1}/render_metadata.py")
    decoder = load_pinned(f"{V1}/native_metadata_wire.py")
    input_bytes("compiled-default-a0-row56-diagnostic-v1/receipt.json")
    request_raw = input_bytes(REQUEST)
    source = renderer.render_source(
        input_bytes("compiled-default-a0-metadata-r0-review-v1/r0_metadata.c"),
        request_raw,
        input_bytes(f"{V1}/metadata_body.c"),
    )
    compiler = sandbox.build(source, "FERRY_PROFILE_FIXTURE")
    require(
        compiler.returncode == 0 and not compiler.stderr,
        "pinned fixture compilation failed",
    )
    image = compiler.stdout
    require(
        len(image) == 68_592 and digest(image) == FIXTURE_ELF,
        "immutable fixture image diverged",
    )
    entry_source = Path(__file__).resolve().with_name("p2_row56_fixture_exec.c")
    require(
        entry_source.resolve(strict=True) == entry_source, "linked fixture entry source"
    )
    require(
        entry_source.is_file() and entry_source.stat().st_size < 4096,
        "fixture entry source size",
    )
    entry_bytes = entry_source.read_bytes()
    require(digest(entry_bytes) == ENTRY_SOURCE, "unreviewed fixture entry source")
    entry_build = sandbox.build(entry_bytes, "FERRY_PROFILE_FIXTURE")
    require(
        entry_build.returncode == 0 and not entry_build.stderr,
        "fixture entry compilation failed",
    )
    entry = entry_build.stdout
    sandbox.verify_image(entry)
    require(digest(entry) == ENTRY_ELF, "immutable entry image diverged")
    cases = run_cases(sandbox, decoder, image, entry, request_raw)
    print(
        json.dumps(
            {
                "schema": "ferry-p2-row56-full-body-synthetic-v1",
                "row": 56,
                "installed_observation": False,
                "historical_code33_cause_attribution": False,
                "a0_ready": False,
                "authority": False,
                "file_body_bytes_read": 0,
                "target_followed": False,
                "entry_sha256": ENTRY_ELF,
                "entry_source_sha256": ENTRY_SOURCE,
                "image_sha256": FIXTURE_ELF,
                "pinned_input_sha256": PINS,
                "observed": cases,
            },
            sort_keys=True,
            separators=(",", ":"),
        )
    )


# no installed execution path or command-line alternatives exist
if __name__ == "__main__":
    main()
