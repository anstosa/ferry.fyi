#!/usr/bin/env python3
"""Bind two ordinary OPTIONS replays without adopting methods or route effects."""

import argparse
import hashlib
import json
import os
import re
import stat
import sys
from pathlib import Path

PAID_HELPER = "rust/tools/paid_options_inventory_binding.py"
PAID_HELPER_SHA256 = "8787340ee230ac07a8e3f2f178b2d0e0e8e512a8bf32771c9f84f18ead29c966"
ROOT = Path(__file__).resolve().parents[2]


def load_shared_helpers() -> dict:
    """Reuse the pinned reader in isolated Python without changing import search paths."""
    path = ROOT / PAID_HELPER
    descriptor = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    with os.fdopen(descriptor, "rb") as stream:
        # special files cannot supply executable bytes or keep the check waiting
        if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
            raise ValueError("invalid pinned OPTIONS input helper")
        data = stream.read(32_769)
    # execute only the verified snapshot, not a reopened path or ambient module
    if hashlib.sha256(data).hexdigest() != PAID_HELPER_SHA256:
        raise ValueError("pinned OPTIONS input helper changed")
    scope = {"__file__": str(path), "__name__": "_verified_paid_options_helpers"}
    exec(compile(data, str(path), "exec"), scope)  # noqa: S102
    return scope


helpers = load_shared_helpers()
CANONICAL = helpers["CANONICAL"]
COVERAGE = helpers["COVERAGE"]
MANIFEST = helpers["MANIFEST"]
STATIC_BINDING = helpers["STATIC_BINDING"]
VERSION = helpers["VERSION"]
PAID_PINS = helpers["PINS"]
digest, read_input, require = (
    helpers[key] for key in ("digest", "read_input", "require")
)

TOOLS = (
    "rust/tools/ordinary_options_inventory_binding.py",
    "rust/tools/check_ordinary_options_inventory.bash",
    "rust/tools/test_ordinary_options_inventory_binding.py",
    PAID_HELPER,
)
SOURCES = (
    "server/server.ts",
    "server/controllers/api/index.ts",
    "server/controllers/api/auth.ts",
    "server/controllers/api/features.ts",
    "server/controllers/api/leaderboards.ts",
    "server/controllers/api/debug.ts",
    "server/controllers/api/admin.ts",
    "server/controllers/api/admin/authorization.ts",
    "server/controllers/api/admin/cameraDetectionAi.ts",
    "server/controllers/api/cameraDetectionDebugger.ts",
    "server/lib/httpApiPolicy.ts",
    "server/lib/httpCachePolicy.ts",
    "server/lib/httpSecurity.ts",
)
FIXTURES = (
    ("late_routes", 23, 27, 26),
    ("environment", 25, 30, 28),
)
PINS = {
    **{
        name: PAID_PINS[name]
        for name in (
            MANIFEST,
            CANONICAL,
            COVERAGE,
            STATIC_BINDING,
            "package.json",
            "yarn.lock",
            "tsconfig.json",
            "node_modules/express/index.js",
            "node_modules/router/index.js",
            "node_modules/cors/lib/index.js",
            "node_modules/typescript/lib/typescript.js",
        )
    },
    "rust/src/http/ordinary_options_late_routes_node_oracle.cjs": "a4ec8e9cb30b97f3fc3166eab7fca1d71cd79d857edd7f44fda3d968f73a3e7b",
    "rust/src/http/ordinary_options_late_routes_node_oracle.tsv": "b54a49595d83397abcc67bae4e47d68b43f9c9cef86f05300ebdeb16f572af94",
    "rust/src/http/ordinary_options_environment_node_oracle.cjs": "4f93b9cb02b8d088a7d7a758cd2d4d42ad1a964bb062cd01ebc11f9fe4e96450",
    "rust/src/http/ordinary_options_environment_node_oracle.tsv": "b0893f68ce7d61382f7db10474424a180c06fd4de71fb814020ac8d55996796d",
    "rust/src/api/ordinary_options_auth_tests.rs": "bb9ac97d4abba41162ff05e248faa8012b91f97968db538b8d04fe86041caefa",
    "rust/src/supporter_source_library_check.py": "4465fe5ec10e64c13941eaf9d2522b503ea5f38fcc902287992e4a2bec62edc8",
}
# preserve separate method registration identities when a router combines their methods
CAMERA = "/api/admin/camera-detection"
ROUTES = (
    ("/api/features", "/me", "all", "featureRouter", ("features-me-no-origin",)),
    ("/api/leaderboards", "/account", "all", "leaderboardRouter", ("account-enabled",)),
    (
        "/api/leaderboards",
        "/preferences",
        "all",
        "leaderboardRouter",
        ("preferences-enabled",),
    ),
    (
        "/api/leaderboards",
        "/checkins/terminals/{terminalId}/status",
        "all",
        "leaderboardRouter",
        ("checkin-status-enabled",),
    ),
    (
        "/api/leaderboards",
        "/checkins/terminals",
        "all",
        "leaderboardRouter",
        ("checkins-terminals-post-enabled",),
    ),
    (
        "/api/leaderboards",
        "/checkins/vessels",
        "all",
        "leaderboardRouter",
        ("checkins-vessels-post-enabled",),
    ),
    (
        "/api/debug",
        "/alert",
        "development",
        "debugRouter",
        ("dev-debug-alert", "dev-debug-alert-slash"),
    ),
    (
        CAMERA,
        "/ai",
        "development",
        "router",
        ("dev-camera-ai", "dev-ai-rate-pair-first", "dev-ai-rate-pair-second"),
    ),
    (
        CAMERA,
        "/camera-detection-areas.json",
        "development",
        "router",
        ("dev-camera-debugger",),
    ),
    (CAMERA, "/capture-runs", "development", "router", ("dev-camera-capture-runs",)),
    (
        "/api/admin",
        "/__test/confirmed-safe-action",
        "test",
        "adminRouter",
        ("test-confirmed-action", "test-confirmed-action-slash"),
    ),
)
MAX_FIXTURE = 32_768
GUARD_ID = "guard.api-debug-camera.get-only"
API_INDEX = "server/controllers/api/index.ts"
ADMIN = "server/controllers/api/admin.ts"
DEBUG = "server/controllers/api/debug.ts"
MOUNTS = {
    "features": (API_INDEX, "apiRouter", "/features", "all", 56),
    "leaderboards": (API_INDEX, "apiRouter", "/leaderboards", "all", 58),
    "debug": (API_INDEX, "apiRouter", "/debug", "development", 60),
    "admin": (API_INDEX, "apiRouter", "/admin", "all", 63),
    "camera-ai": (ADMIN, "adminRouter", "/camera-detection", "development", 50),
    "camera-debugger": (ADMIN, "adminRouter", "/camera-detection", "development", 51),
    "public-camera-guard": (DEBUG, "debugRouter", "/camera-detection", "all", 9),
}


def fixture_path(group: str, extension: str) -> str:
    """Name only a configured isolated fixture input."""
    return f"rust/src/http/ordinary_options_{group}_node_oracle.{extension}"


def read_pinned_input(root: Path, name: str) -> bytes:
    """Return precisely the snapshot that matched the expected digest."""
    data = read_input(root, name)
    require(digest(data) == PINS[name], f"pinned input drift: {name}")
    return data


def load_inputs(root: Path) -> tuple[dict, bytes, dict]:
    """Check the actual canonical, held, source, and fixture inputs before interpretation."""
    sealed = {}
    # all pins are independently checked without importing application code
    for name in PINS:
        data = read_pinned_input(root, name)
        if name in (MANIFEST, CANONICAL, COVERAGE, STATIC_BINDING):
            sealed[name] = data
    manifest = json.loads(sealed[MANIFEST])
    coverage = manifest["operationCoverage"]
    held = json.loads(sealed[STATIC_BINDING])
    held_hashes = {row["path"]: row["sha256"] for row in held["static_inputs"]}
    require(
        manifest["formatVersion"] == "ferry-fyi-backend-operations-v5"
        and manifest["manifestVersion"] == VERSION == "p2-" + manifest["semanticHash"]
        and coverage["manifestVersion"] == VERSION
        and coverage == json.loads(sealed[COVERAGE])
        and manifest["nodeCaseReviewReceipt"]["status"]
        == "source-reviewed-not-execution"
        and held["operation_manifest_id"] == VERSION
        and held["execution_authorized"] is False
        and held["p2_complete"] is False
        and all(
            held_hashes.get(name) == PINS[name]
            for name in (MANIFEST, COVERAGE, CANONICAL)
        ),
        "held P2 lineage mismatch",
    )
    discovered = manifest["sourceDiscovery"]["compositionSources"]
    source_hashes = {}
    # no selected source may silently move away from the inventory's composition bytes
    for name in SOURCES:
        witnesses = [row["sha256"] for row in discovered if row["path"] == name]
        actual = digest(read_input(root, name))
        require(witnesses == [actual], f"canonical source drift: {name}")
        source_hashes[name] = actual
    return manifest, sealed[CANONICAL], source_hashes


def mount_evidence(manifest: dict) -> dict:
    """Bind the exact runtime mount conditions and their source declaration order."""
    discovered = manifest["sourceDiscovery"]["expressRegistrations"]
    evidence = {}
    # the two same-prefix camera routers remain distinct and ordered in the inventory
    for name, (source, receiver, local, environment, line) in MOUNTS.items():
        matches = [
            row
            for row in discovered
            if row["source"] == source
            and row["receiver"] == receiver
            and row["method"] == "USE"
            and row["paths"] == [local]
            and row["environment"] == environment
            and row["line"] == line
        ]
        require(len(matches) == 1, f"{name}: exact mounted router drift")
        evidence[name] = matches[0]
    return evidence


def stage(root: Path, destination: Path) -> None:
    """Copy only declared project leaves into a private offline replay checkout."""
    destination.mkdir(mode=0o700)
    # installed dependency samples stay in the wrapper's read-only tree
    project = {p for p in PINS if not p.startswith("node_modules/")}
    for relative in sorted(project | set(SOURCES) | set(TOOLS)):
        leaf = destination / relative
        leaf.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        leaf.write_bytes(read_input(root, relative))
        leaf.chmod(0o400)
    (destination / "node_modules").symlink_to(
        root / "node_modules", target_is_directory=True
    )


def parse_replay(
    data: bytes, group: str, count: int, width: int, trace_col: int
) -> dict:
    """Retain exact fresh fixture identity and isolate successful automatic responses."""
    require(
        0 < len(data) <= MAX_FIXTURE
        and data.endswith(b"\n")
        and digest(data) == PINS[fixture_path(group, "tsv")],
        f"{group}: fresh oracle replay differs",
    )
    rows = {}
    # a case cannot be duplicated, enter a method handler, or emit a partial result
    for line in data.decode("ascii").removesuffix("\n").split("\n"):
        fields = line.split("\t")
        require(
            len(fields) == width and fields[0] not in rows, f"{group}: invalid case row"
        )
        case, status, allow = fields[:3]
        trace = fields[trace_col].split(",")
        require(
            not any(token.startswith("method-effect:") for token in trace)
            and status in {"200", "204", "400", "401", "403", "404", "429", "500"},
            f"{case}: handler or unsupported terminal",
        )
        methods = allow.split(", ") if allow != "-" else []
        if (
            status == "200"
        ):  # the direct router writes a plain allow list, not an envelope
            require(
                methods == sorted(set(methods))
                and bool(methods)
                and bytes.fromhex(fields[3]) == allow.encode("ascii")
                and fields[4:7] == ["text/plain", str(len(allow)), "-"],
                f"{case}: not a direct automatic reply",
            )
        else:  # controls are never attached to a registered route as executions
            require(not methods, f"{case}: terminal incorrectly exposes methods")
        rows[case] = {"status": int(status), "allow": methods, "trace": trace}
    require(len(rows) == count, f"{group}: case count drift")
    return rows


def bind_fixture_targets(source: bytes, rows: dict) -> None:
    """Tie literal source requests to fresh response IDs without evaluating the fixture."""
    text = source.decode("utf-8")
    # both pinned fixtures keep literal ids and targets together in plain case objects
    for case, row in rows.items():
        matches = re.findall(
            rf'\bid:\s*"{re.escape(case)}"[^{{}}]*?\btarget:\s*"([^"\n]+)"',
            text,
        )
        require(len(matches) == 1, f"{case}: missing literal fixture target")
        row["target"] = matches[0]


def target_matches(template: str, target: str) -> bool:
    """Match only the observed request alias or one concrete route parameter."""
    parts = [
        r"[^/]+" if part.startswith("{") and part.endswith("}") else re.escape(part)
        for part in template.split("/")
    ]
    return (
        re.fullmatch(
            "/".join(parts) + r"/?", target.split("?", 1)[0], re.ASCII | re.IGNORECASE
        )
        is not None
    )


def canonical_declaration(
    text: str, manifest: dict, operation: dict, local: str, receiver: str
) -> dict:
    """Authenticate TS source, coverage, and the actual authored Express route declaration."""
    operation_id = operation["id"]
    path, methods, source = (operation[key] for key in ("path", "methods", "source"))
    coverage = manifest["operationCoverage"]["operations"][operation_id]
    descriptor = coverage["inputDescriptor"]
    require(
        coverage["id"] == operation_id
        and descriptor["path"] == path
        and descriptor["effectiveMethods"] == methods
        and descriptor["implicitHead"] == (methods == ["GET", "HEAD"])
        and coverage["currentImplementation"]["source"] == source
        and coverage["currentImplementation"]["handlerChain"]
        == operation["handlerChain"],
        f"{operation_id}: canonical coverage drift",
    )
    # the generated fixture cannot be the sole authority for a registered method
    blocks = [
        block for block in text.split("\n  },\n") if f'id: "{operation_id}",' in block
    ]
    chain = (
        re.search(r"handlerChain: \[(.*?)\]", blocks[0], re.DOTALL)
        if len(blocks) == 1
        else None
    )
    require(
        len(blocks) == 1
        and f'path: "{path}",' in blocks[0]
        and f"methods: {json.dumps(methods)}," in blocks[0]
        and f'environment: "{operation["environment"]}",' in blocks[0]
        and f'"{source}",' in blocks[0]
        and chain is not None
        and re.findall(r'"(sha256:[0-9a-f]{64})"', chain[1])
        == operation["handlerChain"],
        f"{operation_id}: canonical registry mismatch",
    )
    file, qualifier = source.split(":", 1)
    factory, line = qualifier.rsplit("@", 1)
    express_path = local.replace("{terminalId}", ":terminalId")
    declarations = [
        row
        for row in manifest["sourceDiscovery"]["expressRegistrations"]
        if row["source"] == file
        and row["functionName"] == factory
        and row["line"] == int(line)
        and row["receiver"] == receiver
        and row["method"] == methods[0]
        and row["paths"] == [express_path]
        and row["environment"] in ("all", operation["environment"])
    ]
    require(
        len(declarations) == 1, f"{operation_id}: missing exact express declaration"
    )
    return {
        "id": operation_id,
        "source": source,
        "authority": CANONICAL,
        "registeredMethods": methods,
        "implicitHead": descriptor["implicitHead"],
        "handlerExpressionsSha256": declarations[0]["handlerExpressionsSha256"],
        "registeredOwner": coverage["currentOwner"],
        "registeredStatus": coverage["currentStatus"],
        "registeredEffectScope": coverage["effectScope"],
        "registeredEffectIds": coverage["effectIds"],
    }


def bind_routes(manifest: dict, canonical: bytes, rows: dict) -> list[dict]:
    """Map every automatic success onto the exact contributing registrations."""
    operations = manifest["httpOperations"]
    mounts = mount_evidence(manifest)
    text = canonical.decode("utf-8")
    selected = {}
    results = []
    # register the contribution once even when aliases and repeated rates observe it twice
    for mount, local, environment, receiver, cases in ROUTES:
        path = mount + local
        declarations = [
            canonical_declaration(text, manifest, operation, local, receiver)
            for operation in operations
            if operation["path"] == path and operation["environment"] == environment
        ]
        methods = sorted(
            {method for row in declarations for method in row["registeredMethods"]}
        )
        require(
            bool(methods) and "OPTIONS" not in methods, f"{path}: invalid contributors"
        )
        # each automatic fixture case is a pure method listing over exactly one router
        for case in cases:
            require(
                case not in selected and rows.get(case, {}).get("allow") == methods,
                f"{case}: automatic method attribution mismatch",
            )
            require(
                target_matches(path, rows[case]["target"]),
                f"{case}: fixture target mismatch",
            )
            selected[case] = path
        # debugger registrations are reached only after the AI router falls through
        traversal = [mount.removeprefix("/api/")]
        if mount == CAMERA:
            traversal = ["admin", "camera-ai"]
            if local != "/ai":
                traversal.append("camera-debugger")
        require(
            all(name in mounts for name in traversal), f"{path}: unbound mount owner"
        )
        results.append(
            {
                "mount": mount,
                "path": path,
                "environment": environment,
                "allow": methods,
                "cases": cases,
                "mountedTraversal": traversal,
                "associatedExistingRegistrations": sorted(
                    declarations, key=lambda row: row["id"]
                ),
                "associatedRegistrationEffectsEntered": False,
            }
        )
    require(
        set(selected) == {case for case, row in rows.items() if row["status"] == 200},
        "unattributed automatic result",
    )
    return results


def project(root: Path, late: bytes, environment: bytes) -> dict:
    """Produce detached evidence without modifying canonical methods or any gate."""
    manifest, canonical, source_hashes = load_inputs(root)
    rows = {}
    # reject collisions between independently replayed fixtures
    for data, spec in zip((late, environment), FIXTURES, strict=True):
        group_rows = parse_replay(data, *spec)
        source = read_pinned_input(root, fixture_path(spec[0], "cjs"))
        bind_fixture_targets(source, group_rows)
        require(not (rows.keys() & group_rows.keys()), "cross-oracle case overlap")
        rows.update(group_rows)
    guard = [row for row in manifest["routeGuards"] if row["id"] == GUARD_ID]
    mounts = mount_evidence(manifest)
    require(
        len(guard) == 1
        and guard[0]["environment"] == "development"
        and guard[0]["source"]["handlerExpressionsSha256"]
        == mounts["public-camera-guard"]["handlerExpressionsSha256"]
        and guard[0]["source"]["apiMountHandlerExpressionsSha256"]
        == mounts["debug"]["handlerExpressionsSha256"]
        and guard[0]["admittedMethods"] == ["GET"]
        and not guard[0]["effectIds"]
        and guard[0]["rejection"]
        == {"status": 404, "body": "empty", "stage": "before-child-router"},
        "development guard ownership drift",
    )
    return {
        "schema": "ferry-p2-candidate-ordinary-options-binding-v1",
        "manifestVersion": VERSION,
        "coverageHash": manifest["operationCoverage"]["coverageHash"],
        "nodeCaseReviewReceipt": manifest["nodeCaseReviewReceipt"],
        "mountDeclarations": mounts,
        "inputHashes": PINS,
        "sourceHashes": source_hashes,
        "toolHashes": {name: digest(read_input(root, name)) for name in TOOLS},
        "caseCount": len(rows),
        "automaticCaseCount": sum(row["status"] == 200 for row in rows.values()),
        "automaticMethodListings": bind_routes(manifest, canonical, rows),
        "guard": {
            "id": GUARD_ID,
            "cases": ["dev-debug-camera-guard", "dev-debug-camera-malformed"],
            "mountedTraversal": ["debug", "public-camera-guard"],
        },
        "earlierOrFallbackControls": {
            case: row for case, row in rows.items() if row["status"] != 200
        },
        "canonicalMutation": False,
        "executedDependencyClosureVerified": False,
        "executionAuthorized": False,
        "operationalAdmission": False,
        "runtimeAuthority": False,
        "p2Complete": False,
    }


def main() -> None:
    """Select one bounded replay or stage operation."""
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--stage", type=Path)
    mode.add_argument("--validate-inputs", action="store_true")
    mode.add_argument("--project", type=Path, nargs=2)
    args = parser.parse_args()
    # run staging and verification in separate invocations inside offline scratch
    if args.stage:
        stage(ROOT, args.stage)
    elif args.validate_inputs:
        load_inputs(ROOT)
    else:
        group_data = [
            read_input(Path("/"), str(path.absolute())) for path in args.project
        ]
        print(json.dumps(project(ROOT, *group_data), indent=2, sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError) as error:
        sys.exit(str(error))
