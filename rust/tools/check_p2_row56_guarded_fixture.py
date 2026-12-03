"""Prove one-row diagnostic transport with a real native guardian in a fixture."""

import hashlib
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
P2 = HERE.parents[1] / ".omx/performance/backend/rust-rewrite-20261113/p2"
OLD_KERNEL = P2 / "compiled-default-a0-row56-kernel-fixture-v1"
FILES = {
    "kernel_renderer": (
        OLD_KERNEL / "render_fixture.py",
        "41614f2136b3caebd30d150c45cf448ca98c9e3fc59225f2712c8591eef51aec",
    ),
    "synthetic_guard_helpers": (
        HERE / "check_p2_row56_full_body_fixture.py",
        "72e91bf6d56a482146551b1e338faf7008bf9b6e385ee5237b3c79819bd58ef7",
    ),
    "guardian_source": (
        P2 / "compiled-default-a0-parent-native-metadata-v1/metadata_guardian.c",
        "e04ccf9ed220213ec28a8532cfa879aaf2f24dc758d4a7c6bf01e5aa23911170",
    ),
    "full_body_receipt": (
        P2 / "row56-full-body-synthetic-receipt-v1.json",
        "d4f8e5f2a2626c12cb946c9ebb4ac9f2b3292c60409a332df00c8f451f43e2e0",
    ),
}
FROZEN_KERNEL_SOURCE = (
    "1612df4f0b51782680bb56cc869222706fadcce74d6bf7fa34589d6a5a82c5aa"
)
GUARDED_SOURCE = "8ea01ebd4ee9171e1e385cfe0e40d6c289dea126deb874c30dca4b1838d7a1fe"
GUARDED_IMAGE = "f82b87c2e149edc1751cc671b7bbc85528090f0db99145edb0f5e9025fe16211"
ABSOLUTE = "/usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2"
RELATIVE = "../lib/x86_64-linux-gnu/ld-linux-x86-64.so.2"
PREFIX = "K1|row=56|category="
SUFFIX = "|authority=0|ready=0|content=0|installed=0\n"
WIRE_CATEGORIES = (
    "exact",
    "named-path",
    "ancestor-policy",
    "leaf-policy",
    "literal-read",
    "literal-unsafe",
    "unsafe-literal-known-relative",
    "literal-mismatch",
)


def require(ok, message):
    """Reject partial or different proof before any report."""
    # installed execution is not part of this surface
    if not ok:
        raise ValueError(message)


def sha(raw):
    """Digest only bounded program bytes and synthetic results."""
    return hashlib.sha256(raw).hexdigest()


def read_exact(path, digest):
    """Read a local bounded file only at its exact frozen identity."""
    require(path.resolve(strict=True) == path and path.is_file(), "linked proof input")
    with path.open("rb") as stream:
        raw = stream.read(131_073)
    require(0 < len(raw) <= 131_072 and sha(raw) == digest, "proof input pin")
    return raw


def module_bytes(key):
    """Load the verified buffer without a second source read."""
    path, digest = FILES[key]
    name = f"_guarded_row56_{key}"
    require(name not in sys.modules, "duplicate fixture module")
    spec = importlib.util.spec_from_file_location(name, path)
    require(spec is not None, "fixture module spec")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    # execute only a verified buffer, never an unchecked path on import
    exec(compile(read_exact(path, digest), str(path), "exec"), vars(module))  # noqa: S102
    return module


def replace_region(source, start, end, replacement=b""):
    """Change exactly one documented insertion span of verified source."""
    require(source.count(start) == source.count(end) == 1, "reviewed markers drifted")
    left = source.index(start)
    right = source.index(end)
    require(left < right, "reviewed marker order")
    return source[:left] + replacement + source[right:]


def terminal_wire(category):
    """Return the full fixed category record, never the actual link literal."""
    return f"{PREFIX}{category}{SUFFIX}".encode("ascii")


def guarded_source(kernel_source, guardian):
    """Join the reviewed one-row worker and existing direct-child custodian."""
    require(sha(kernel_source) == FROZEN_KERNEL_SOURCE, "kernel renderer drift")
    require(
        b'#error "row56 kernel witness has no installed profile"' in kernel_source,
        "must deny an installed profile at compile time",
    )
    # let the existing guardian own the only entry point
    standalone = b"__attribute__((naked, noreturn)) void _start(void)"
    require(kernel_source.count(standalone) == 1, "standalone worker entry drift")
    worker = kernel_source[: kernel_source.index(standalone)]
    worker = worker.replace(
        b"row56_main(uintptr_t *stack)", b"metadata_main(uintptr_t *stack)"
    )
    # the separately pinned static fixture shim proved exact empty child vectors
    worker = replace_region(
        worker,
        b"  /* bwrap supplies only PWD=/",
        b"  if (ferry_syscall3(__NR_close_range",
        b"  /* accept only the vector already checked by the guardian */\n"
        b"  if (stack == NULL || stack[0] != 1U || stack[1] == 0U ||\n"
        b"      stack[2] != 0U || stack[3] != 0U) {\n"
        b"    ferry_exit(FERRY_INPUT);\n  }\n",
    )
    # accept only exact raw-free records in a separate closed guardian grammar
    checks = []
    for category in WIRE_CATEGORIES:
        literal = json.dumps(terminal_wire(category).decode("ascii"))
        checks.append(
            f"(size == sizeof({literal}) - 1U && "
            f"guard_fragment(wire, size, 0, {literal}, size))"
        )
    predicate = (
        "static int guard_wire(const char *wire, size_t size) {\n  return "
        + " ||\n         ".join(checks)
        + ";\n}\n\n"
    ).encode("ascii")
    guardian = replace_region(
        guardian,
        b"/* accept only the embedded observer's fixed success grammar */",
        b"/* peek and consume one exact direct child terminal record",
        predicate,
    )
    guardian = replace_region(
        guardian,
        b"/* validate and correlate one exact typed child hold",
        b"/* collect one exact wire and its pipe eof",
    )
    guardian = replace_region(
        guardian,
        b"  if (child_status == 0) {",
        b"  if (!guard_now(&completed) || completed >= work_deadline) {",
        b"  /* no unverified status, partial output or legacy H1 wire is released */\n"
        b"  if (child_status != 0 || !guard_wire(wire, used)) {\n"
        b"    ferry_exit(GUARD_EXIT_RESULT);\n  }\n",
    )
    wire_cap = b"GUARD_WIRE_CAP = 4096,"
    require(guardian.count(wire_cap) == 1, "guardian output cap changed")
    guardian = guardian.replace(wire_cap, b"GUARD_WIRE_CAP = 192,")
    return worker + b"\n#define FERRY_PARENT_GUARDED 1\n" + guardian


def build_fixture(sandbox, source):
    """Compile only the bounded synthetic translation unit."""
    result = sandbox.build(source, "FERRY_PROFILE_FIXTURE")
    require(result.returncode == 0 and not result.stderr, "fixed fixture build failed")
    sandbox.verify_image(result.stdout)
    return result.stdout


def observe(sandbox, root, image, entry, probe=""):
    """Run just sealed static images and the fresh synthetic directory tree."""
    image_fd = sandbox.image_fd(image)
    try:
        entry_fd = sandbox.image_fd(entry)
        try:
            return subprocess.run(
                (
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
                    "/",
                    "--",
                    "/fixture-exec",
                    *((probe,) if probe else ()),
                ),
                input=b"",
                capture_output=True,
                check=False,
                timeout=12,
                env=sandbox.ENV,
                pass_fds=(image_fd, entry_fd),
            )
        finally:
            os.close(entry_fd)
    finally:
        os.close(image_fd)


def worker_fault(source, category, code):
    """Build a fixture-only control that exercises receiver rejection."""
    literal = json.dumps(terminal_wire(category).decode("ascii"))
    # stall after writing a valid category without retiring the child
    terminal = "  for (;;) { (void)ferry_syscall1(__NR_pause, 0); }\n"
    if code is not None:
        terminal = f"  ferry_exit({code});\n"
    injection = (
        f"  static const char rejected[] = {literal};\n"
        f"  (void)ferry_syscall3(__NR_write, 1, (long)rejected, sizeof(rejected) - 1U);\n"
        + terminal
    ).encode("ascii")
    marker = b"  /* accept only the vector already checked by the guardian */\n"
    require(source.count(marker) == 1, "fixture fault-insertion drift")
    return source.replace(marker, injection + marker, 1)


def run_cases(sandbox, source, image, entry):
    """Require receiver enforcement, not merely a local wire parser unit test."""
    observed = {}
    with tempfile.TemporaryDirectory(
        prefix="ferry-row56-guarded-", dir="/dev/shm"
    ) as temp:
        work = Path(temp)
        for label, literal, category in (
            ("absolute", ABSOLUTE, "exact"),
            ("known-relative", RELATIVE, "unsafe-literal-known-relative"),
            ("mismatch", "different-fixture.so", "literal-mismatch"),
            ("missing", None, "named-path"),
        ):
            root, _ = sandbox.root_for(work, label, literal)
            result = observe(sandbox, root, image, entry)
            require(
                result.returncode == 0 and not result.stderr,
                f"guardian hold: {label} (exit {result.returncode})",
            )
            require(
                result.stdout == terminal_wire(category), "guarded category mismatch"
            )
            observed[label] = category
        for label, probe in (("argv-injection", "a"), ("env-injection", "e")):
            result = observe(sandbox, work / "absolute", image, entry, probe)
            require(
                result.returncode == 71 and not result.stdout and not result.stderr,
                "guardian startup hold",
            )
            observed[label] = 71
        # reject both wire shape and a valid wire paired with wrong terminal status
        for label, category, status, guardian_status in (
            ("unknown-category", "unrecognized", 0, 75),
            ("wire-status-conflict", "exact", 20, 75),
            ("valid-wire-stalled-child", "exact", None, 73),
        ):
            bad_image = build_fixture(sandbox, worker_fault(source, category, status))
            result = observe(sandbox, work / "absolute", bad_image, entry)
            require(
                result.returncode == guardian_status
                and not result.stdout
                and not result.stderr,
                f"guardian child retirement hold: {label} (exit {result.returncode})",
            )
            observed[label] = guardian_status
    return observed


def main():
    """Produce a raw-free non-authority receipt from the fixture alone."""
    require(
        len(sys.argv) == 1
        and sys.flags.isolated
        and sys.flags.no_site
        and sys.flags.dont_write_bytecode,
        "isolated fixture command required",
    )
    helpers = module_bytes("synthetic_guard_helpers")
    sandbox = helpers.load_pinned(helpers.KERNEL)
    renderer = module_bytes("kernel_renderer")
    source = guarded_source(
        renderer.fixture_source(), read_exact(*FILES["guardian_source"])
    )
    require(sha(source) == GUARDED_SOURCE, "guarded executable source pin")
    require(
        not json.loads(read_exact(*FILES["full_body_receipt"]))[
            "installed_observation"
        ],
        "wrong evidence purpose",
    )
    entry = build_fixture(
        sandbox, read_exact(HERE / "p2_row56_fixture_exec.c", helpers.ENTRY_SOURCE)
    )
    require(sha(entry) == helpers.ENTRY_ELF, "entry executable drift")
    image = build_fixture(sandbox, source)
    require(sha(image) == GUARDED_IMAGE, "guarded executable image pin")
    observed = run_cases(sandbox, source, image, entry)
    print(
        json.dumps(
            {
                "schema": "ferry-p2-row56-guarded-synthetic-v1",
                "authority": False,
                "installed_observation": False,
                "a0_ready": False,
                "historical_code33_cause_attribution": False,
                "file_body_bytes_read": 0,
                "target_followed": False,
                "result_gated_on_exact_child_reap": True,
                "source_sha256": sha(source),
                "image_sha256": sha(image),
                "pinned_inputs": {key: value[1] for key, value in FILES.items()},
                "observed": observed,
            },
            sort_keys=True,
            separators=(",", ":"),
        )
    )


# this proof never dispatches a host command or grants live authority
if __name__ == "__main__":
    main()
