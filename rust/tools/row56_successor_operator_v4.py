"""Source-only v4 candidate for the held row-56 literal diagnostic."""

import builtins
import hashlib
import json
import os
import re
import stat
import sys
import time
from contextlib import ExitStack, contextmanager
from types import ModuleType

REPO = "/home/ubuntu/ferry.fyi"
TOOLS = ("rust", "tools")
P2 = (".omx", "performance", "backend", "rust-rewrite-20261113", "p2")
PRIOR = P2 + ("compiled-default-a0-parent-native-metadata-v1",)
STATE = P2 + ("row56-literal-diagnostic-v3",)
PACKET = STATE + ("held-operator-packet-v4.json",)
LEDGER = (".omx", "ultragoal")
LEGACY = P2 + ("compiled-default-a0-parent-native-metadata-v2", "metadata_operator.py")
LEGACY_SHA = "24efddfbcc5d1271568a3ecf1aced4450707819e22b74943da15a5d3953ac137"
BOOTSTRAP_SHA = "6e3330afebc292d6fc36cf1ba4d8f9a6fdf1d98d971fdc3cc5a54467124f317d"
SCOPE_SHA = "b4b5f6d59f6f098dac4732bedc906e9b5c972ec86cdbdd5608d450dcdba0651c"
IMAGE_SHA = "0298fcb43b91d9af036fb5928ea3ac13e5b0ba1b838db4e104ec96c432e23f4f"
SOURCE_SHA = "4d7e2427b69d46a98eeca7606b66d47ef952035762fabb451152a6d28559aead"
IMAGE_BYTES = 15_808
PREEXEC_NS = 1_000_000_000
ACCEPTANCE_NS = 10_000_000_000
MAX_LOCAL = 65_536
MODE_VERIFY = "--verify"
MODE_LIVE = "--observe-approved-once"
SOURCE_FILES = {
    "routine": TOOLS + ("row56_successor_operator_v4.py",),
    "image_preview": TOOLS + ("preview_p2_row56_held_image.py",),
    "wire": TOOLS + ("row56_successor_wire.py",),
    "custody": TOOLS + ("row56_successor_custody_v4.py",),
    "marker": TOOLS + ("row56_one_shot_marker_v4.py",),
    "transport": PRIOR + ("sealed_transport.py",),
    "legacy_scope": LEGACY,
    "identity_receipt": P2 + ("row56-held-image-identities-v1.json",),
}
BASE_PINS = {
    "image_preview": "4f703982d4f722117aed008918dc299599802de2a0cce72486b73d2c17b908d4",
    "identity_receipt": "648ffe6fd5cb5ab45b0d3acf47bd16795939ed292c861bbd6a7abe2e1819ec55",
    "legacy_scope": LEGACY_SHA,
    "transport": "cafa14dab6e77e332ff7861e1003d7716ae6c57610db4ac628323be53ec8be56",
}


class OperatorHold(Exception):
    """Do not report raw environment, authorization records or target output."""


def require(ok):
    """Keep a single fail-closed result for launch admission failures."""
    if not ok:
        raise OperatorHold("held row56 operator")


def sha(raw):
    """Hash exact bytes only."""
    return hashlib.sha256(raw).hexdigest()


def canonical(value):
    """Return deterministic one-line ASCII JSON."""
    return (
        json.dumps(
            value,
            sort_keys=True,
            ensure_ascii=True,
            separators=(",", ":"),
            allow_nan=False,
        )
        + "\n"
    ).encode("ascii")


def frozen_packet(sources):
    """Describe one held scope; its bytes do not grant a launch."""
    require(type(sources) is dict and sources.keys() == SOURCE_FILES.keys())
    require(
        all(
            type(digest) is str and re.fullmatch(r"[0-9a-f]{64}", digest)
            for digest in sources.values()
        )
    )
    require(all(sources[key] == pin for key, pin in BASE_PINS.items()))
    return canonical(
        {
            "schema": "ferry-p2-row56-held-operator-packet-v4",
            "purpose": "p2-a0-row56-literal-diagnostic-v4",
            "row": 56,
            "read_mode": "literal-no-follow-no-content-no-other-row",
            "authority": False,
            "execution_authorized": False,
            "scope_sha256": SCOPE_SHA,
            "bootstrap_sha256": BOOTSTRAP_SHA,
            "compiled_source_sha256": SOURCE_SHA,
            "image_sha256": IMAGE_SHA,
            "image_bytes": IMAGE_BYTES,
            "supervision": {
                "preexec_ns": PREEXEC_NS,
                "acceptance_ns": ACCEPTANCE_NS,
                "native_work_ns": 8_000_000_000,
                "native_cleanup_ns": 2_000_000_000,
            },
            "sources": sources,
        }
    )


def load_local(raw, name, path, local_imports=None):
    """Bind verified source bytes without inheriting a local import search path."""
    module = ModuleType(name)
    module.__file__ = path
    require(name not in sys.modules)
    sys.modules[name] = module

    def resolve(request, *args, **kwargs):
        """Allow exact dependency handles rather than a filesystem reread."""
        if local_imports is not None and request in local_imports:
            return local_imports[request]
        return builtins.__import__(request, *args, **kwargs)

    module.__dict__["__builtins__"] = dict(vars(builtins), __import__=resolve)
    # the caller verifies the exact packet or hardcoded bootstrap hash first
    exec(compile(raw, path, "exec", dont_inherit=True), module.__dict__)  # noqa: S102
    return module


def build_image(preview):
    """Reproduce the exact held image, never a candidate file from the target."""
    fixture = preview.load_fixture_runner()
    verified = json.loads(
        fixture.read_exact(
            fixture.P2 / "row56-guarded-synthetic-receipt-v1.json",
            preview.FIXTURE_RECEIPT_SHA,
        )
    )
    require(
        verified["installed_observation"] is False
        and verified["result_gated_on_exact_child_reap"] is True
    )
    helper = fixture.module_bytes("synthetic_guard_helpers")
    sandbox = helper.load_pinned(helper.KERNEL)
    renderer = fixture.module_bytes("kernel_renderer")
    guarded = fixture.guarded_source(
        renderer.fixture_source(), fixture.read_exact(*fixture.FILES["guardian_source"])
    )
    source = preview.held_source(fixture, guarded)
    require(sha(source) == SOURCE_SHA)
    compiled = sandbox.build(source, "FERRY_PROFILE_INSTALLED")
    require(compiled.returncode == 0 and not compiled.stderr)
    require(len(compiled.stdout) == IMAGE_BYTES and sha(compiled.stdout) == IMAGE_SHA)
    sandbox.verify_image(compiled.stdout)
    return compiled.stdout


def finish_observation(scope, image, transport, wire, clock, verify_custody):
    """Observe only after the caller has durably spent and closed the marker scope."""
    require(
        type(image) is bytes and len(image) == IMAGE_BYTES and sha(image) == IMAGE_SHA
    )
    require(scope.repository_matches())
    started = clock()
    deadline = started + ACCEPTANCE_NS
    # this is the only platform anchor on the approved host path
    with scope.held_root() as root:
        opening = scope.root_anchor(root)
        verify_custody()
        result = transport.run_sealed(image, IMAGE_SHA, started + PREEXEC_NS, deadline)
        verify_custody()
        require(
            scope.root_anchor(root) == opening
            and scope.repository_matches()
            and clock() < deadline
        )
        if type(result) is transport.Completed:
            shape = wire.decode_guarded_shape(
                stdout=result.wire, stderr=b"", exit_code=result.exit_code
            )
            require(type(shape) is wire.DecodedShape)
            projection = {
                "status": "literal-classified",
                "category": shape.category.value,
                "installed_observation": True,
            }
        else:
            # the pinned transport reduces a retired refusal to a raw-free hold
            require(type(result) is transport.Hold)
            projection = {"status": "transport-held", "installed_observation": False}
    require(clock() < deadline)
    return projection, deadline


def dispatch(mode, packet_sha256, scope, image, marker, transport, wire, clock):
    """Keep scope admission and exclusive spending ahead of any host anchor."""
    require(mode in (MODE_VERIFY, MODE_LIVE) and scope.repository_matches())
    require(
        type(image) is bytes and len(image) == IMAGE_BYTES and sha(image) == IMAGE_SHA
    )
    with scope.held_custody() as directories:
        result = marker.check_lease(
            *directories, packet_sha256, spend=mode == MODE_LIVE
        )
        require(result.packet_sha256 == packet_sha256 and scope.repository_matches())
        require(scope.custody_still_named(directories))
        if mode == MODE_VERIFY:
            require(result.marker_spent is False)
            require(result.marker_identity is None)
            return {
                "status": "offline-packet-verified",
                "ledger_bytes": result.ledger_bytes,
                "ledger_records": result.ledger_records,
                "installed_observation": False,
            }, None
        require(result.marker_spent is True)
        initial_payload, initial_shape = marker.read_snapshot(
            directories[2], marker.MARKER_NAME, 65, private=True
        )
        require(initial_payload == (packet_sha256 + "\n").encode("ascii"))
        require(initial_shape == result.marker_identity)

        def verify_custody():
            """Do not detach the spent marker from its exact directory identity."""
            require(scope.custody_still_named(directories))
            payload, current_shape = marker.read_snapshot(
                directories[2], marker.MARKER_NAME, 65, private=True
            )
            require(payload == initial_payload and current_shape == initial_shape)

        verify_custody()
        return finish_observation(scope, image, transport, wire, clock, verify_custody)


class RetainedScope:
    """Use the pinned same-host namespace and descriptor policy unchanged."""

    def __init__(self, legacy, repo, namespace):
        """Borrow the caller's verified repository and namespace descriptors."""
        self.legacy = legacy
        self.repo = repo
        self.namespace = namespace

    def repository_matches(self):
        """Do not silently adopt a different mount namespace or repository."""
        return self.legacy.operator_scope(self.repo, self.namespace) == SCOPE_SHA

    @contextmanager
    def held_custody(self):
        """Hold exact same-device directory ancestry for all three scopes."""
        with ExitStack() as owners:
            yield tuple(
                owners.enter_context(self.legacy.local_dir(self.repo, path))
                for path in (LEDGER, PRIOR, STATE)
            )

    @contextmanager
    def held_root(self):
        """Open the only diagnostic root after exclusive spending."""
        fd = os.open("/", self.legacy.FD_DIR)
        try:
            yield fd
        finally:
            os.close(fd)

    def root_anchor(self, fd):
        """Compare stable no-follow directory and exact self mount facts."""
        return self.legacy._root_anchor(fd)

    def custody_still_named(self, directories):
        """Require the same named directory inodes rather than trusting old fds alone."""
        with self.held_custody() as current:
            return tuple(
                self.legacy._node(os.fstat(fd)) for fd in directories
            ) == tuple(self.legacy._node(os.fstat(fd)) for fd in current)


def main():
    """Require a separately reviewed exact packet and current user grant."""
    require(len(sys.argv) == 3 and sys.argv[1] in (MODE_VERIFY, MODE_LIVE))
    mode, packet_sha256 = sys.argv[1:]
    require(re.fullmatch(r"[0-9a-f]{64}", packet_sha256))
    # a direct script entry is not a source-bound launcher even with a valid packet
    startup = sys.orig_argv
    require(
        len(startup) == 9
        and startup[:5] == ["/usr/bin/python3.14", "-I", "-S", "-B", "-c"]
    )
    require(
        sha(startup[5].encode()) == BOOTSTRAP_SHA
        and startup[7:] == [mode, packet_sha256]
    )
    require(stat.S_ISFIFO(os.fstat(1).st_mode))
    legacy_path = os.path.join(REPO, *LEGACY)
    fd = os.open(
        legacy_path, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK
    )
    try:
        require(stat.S_ISREG(os.fstat(fd).st_mode))
        raw = os.read(fd, MAX_LOCAL + 1)
    finally:
        os.close(fd)
    require(0 < len(raw) <= MAX_LOCAL and sha(raw) == LEGACY_SHA)
    legacy = load_local(raw, "_row56_legacy_scope", legacy_path)
    legacy._credentials()
    os.set_blocking(1, False)
    with ExitStack() as owners:
        repo = os.open(REPO, legacy.FD_DIR)
        owners.callback(os.close, repo)
        namespace = os.open(legacy._NAMESPACE, os.O_RDONLY | os.O_CLOEXEC)
        owners.callback(os.close, namespace)
        scope = RetainedScope(legacy, repo, namespace)
        require(scope.repository_matches())
        held = legacy._read(repo, PACKET, MAX_LOCAL)
        require(sha(held) == packet_sha256)
        inputs = {
            key: legacy._read(repo, path, MAX_LOCAL)
            for key, path in SOURCE_FILES.items()
        }
        require(sha(inputs["routine"]) == startup[6])
        require(
            held == frozen_packet({key: sha(value) for key, value in inputs.items()})
        )

        def pinned(key, dependencies=None):
            """Interpret only roles named in the exact immutable packet."""
            return load_local(
                inputs[key],
                "_row56_" + key,
                os.path.join(REPO, *SOURCE_FILES[key]),
                dependencies,
            )

        custody = pinned("custody")
        marker = pinned("marker", {"row56_successor_custody_v4": custody})
        transport = pinned("transport")
        wire = pinned("wire")
        image = build_image(pinned("image_preview"))
        outcome, deadline = dispatch(
            mode,
            packet_sha256,
            scope,
            image,
            marker,
            transport,
            wire,
            time.monotonic_ns,
        )
    # do not infer historical cause or any higher-level readiness from this category
    report = canonical(
        {
            **outcome,
            "packet_sha256": packet_sha256,
            "image_sha256": IMAGE_SHA,
            "row": 56,
            "authority": False,
            "a0_ready": False,
            "content_bytes_read": 0,
            "target_followed": False,
            "historical_cause_proven": False,
        }
    )
    require(deadline is None or time.monotonic_ns() < deadline)
    require(0 < len(report) <= 1024 and os.write(1, report) == len(report))


# the code does not manufacture the externally required fresh approval
if __name__ == "__main__":
    try:
        main()
    except Exception:  # noqa: BLE001 - publish no captured diagnostics on hold
        raise SystemExit(81) from None
