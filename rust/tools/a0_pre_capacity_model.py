"""Pure arithmetic and supplied-identity validation for pre-A0 capacity.

The actual observer and its independently authenticated coverage are absent.
Even a structurally valid and numerically sufficient input stays held.
"""

from __future__ import annotations

import json
import re

C = 640 * 1024**3
K = 2_204_106_752
F = 425_624_522
R = 16_777_216
H = 20_971_520
U64_MAX = 2**64 - 1
SPAN_NS = 90_000_000_000
AGE_NS = 120_000_000_000
RECEIPT_MAX = 262_144
OBSERVATION_MAX = 64 * 1024**2
SAMPLE_KEYS = {
    "host_sha256",
    "boot_sha256",
    "captured_ns",
    "volumes",
    "references",
    "mem_total",
    "swap_total",
    "mem_available",
    "swap_free",
    "tmpfs_available",
    "tmpfs_unit",
}
VOLUME_KEYS = {
    "identity_sha256",
    "kind",
    "total_bytes",
    "used_bytes",
    "available_bytes",
    "allocation_unit",
}
REFERENCE_KEYS = {"role", "identity_sha256", "volume_sha256"}
ROLE_LIMITS = {
    "guest-root": 1,
    "windows-backing": 1,
    "registration": 128,
    "process-storage": 16_384,
    "mount": 4_112,
    "volume": 256,
}
KINDS = {"guest-filesystem", "windows-volume"}
SHA = re.compile(r"[0-9a-f]{64}\Z")


# enforce the exact supplied record shape at each boundary
def fields(value: object, keys: set[str]) -> dict:
    # reject any unexpected key or non-record
    if type(value) is not dict or value.keys() != keys:
        raise ValueError("record fields differ")
    return value


# validate a finite unsigned numeric input
def integer(value: object) -> int:
    # bool is not a byte count
    if type(value) is not int or not 0 <= value <= U64_MAX:
        raise ValueError("invalid unsigned integer")
    return value


# perform checked arithmetic without wrapping
def add(*values: int) -> int:
    return integer(sum(integer(value) for value in values))


# accept only an opaque canonical identifier
def digest(value: object) -> str:
    # reject unbounded or malformed identifiers
    if type(value) is not str or not SHA.fullmatch(value):
        raise ValueError("invalid identity digest")
    return value


# validate supplied volume measurements and deduplicate exact equal rows
def volumes(value: object) -> dict[str, dict]:
    # reject excess input before building the index
    if type(value) is not list or not 1 <= len(value) <= 256:
        raise ValueError("volume count differs")
    result = {}
    # retain one row per supplied exact identity
    for row in value:
        fields(row, VOLUME_KEYS)
        key = digest(row["identity_sha256"])
        # only known local universe classifications are representable
        if type(row["kind"]) is not str or row["kind"] not in KINDS:
            raise ValueError("unknown storage universe")
        total = integer(row["total_bytes"])
        used = integer(row["used_bytes"])
        available = integer(row["available_bytes"])
        unit = integer(row["allocation_unit"])
        # refuse impossible amounts and conflicting identity duplicates
        if not 0 < unit <= total or add(used, available) > total:
            raise ValueError("inconsistent volume measurements")
        # only exact duplicate observations may be counted once
        if key in result and result[key] != row:
            raise ValueError("ambiguous duplicate volume")
        result[key] = row
    return result


# resolve supplied references without asserting the observer found them all
def references(value: object, known: dict[str, dict]) -> tuple[dict, str, str]:
    # require finite catalog framing
    if type(value) is not list or len(value) > sum(ROLE_LIMITS.values()):
        raise ValueError("reference count differs")
    result = {}
    counts = dict.fromkeys(ROLE_LIMITS, 0)
    targets = {}
    # require every observed reference to resolve to a charged universe
    for row in value:
        fields(row, REFERENCE_KEYS)
        role = row["role"]
        # reject unknown role or new unsupported storage classes
        if type(role) is not str or role not in ROLE_LIMITS:
            raise ValueError("unknown reference role")
        key = (role, digest(row["identity_sha256"]))
        backing = digest(row["volume_sha256"])
        counts[role] += 1
        # preserve unique references and bounded roles
        if key in result or backing not in known or counts[role] > ROLE_LIMITS[role]:
            raise ValueError("duplicate, unresolved or excess reference")
        result[key] = backing
        # bind the required separate guest and Windows free-space observations
        if role in {"guest-root", "windows-backing"}:
            kind = "guest-filesystem" if role == "guest-root" else "windows-volume"
            # reject an incorrectly classified free-space target
            if known[backing]["kind"] != kind:
                raise ValueError("free-space target kind differs")
            targets[role] = backing
    # every measured volume must have a supplied reference and both targets
    if set(result.values()) != known.keys() or set(targets) != {
        "guest-root",
        "windows-backing",
    }:
        raise ValueError("incomplete supplied reference relation")
    return result, targets["guest-root"], targets["windows-backing"]


# derive static identities from one strictly shaped observation
def sample(value: object) -> tuple:
    data = fields(value, SAMPLE_KEYS)
    table = volumes(data["volumes"])
    refs, guest, windows = references(data["references"], table)
    host = digest(data["host_sha256"])
    boot = digest(data["boot_sha256"])
    captured = integer(data["captured_ns"])
    memory = integer(data["mem_total"])
    swap = integer(data["swap_total"])
    memory_available = integer(data["mem_available"])
    swap_available = integer(data["swap_free"])
    tmpfs = integer(data["tmpfs_available"])
    unit = integer(data["tmpfs_unit"])
    # require an actual positive configured memory and allocation unit
    if not memory or not unit or memory_available > memory or swap_available > swap:
        raise ValueError("invalid volatile measurement")
    static = {
        key: (row["kind"], row["total_bytes"], row["allocation_unit"])
        for key, row in table.items()
    }
    return (
        host,
        boot,
        captured,
        table,
        refs,
        guest,
        windows,
        add(memory, swap),
        add(memory_available, swap_available),
        tmpfs,
        unit,
        (static, memory, swap),
    )


# compute conservative arithmetic for supplied rows only
def evaluate(samples: list[dict], now_ns: int) -> dict:
    # reject arbitrary sample counts and oversized evidence
    if type(samples) is not list or len(samples) != 2:
        raise ValueError("exactly two observations required")
    first, second = (sample(value) for value in samples)
    # encode only the already count-bounded and structurally validated rows
    size = len(json.dumps(samples, separators=(",", ":"), allow_nan=False).encode())
    # bound supplied observations separately from the smaller emitted receipt
    if size > OBSERVATION_MAX:
        raise ValueError("observation bytes exceed ceiling")
    ah, ab, at, av, ar, ag, aw, am, ap, af, au, ast = first
    bh, bb, bt, bv, br, bg, bw, bm, bp, bf, bu, bst = second
    now = integer(now_ns)
    # require stable supplied scope and physical identities between samples
    if (ah, ab, ar, ag, aw, au, ast) != (bh, bb, br, bg, bw, bu, bst):
        raise ValueError("static observation drift")
    # reject reversed, stale or cross-window observations
    if not at < bt <= now or bt - at > SPAN_NS or now - at > AGE_NS:
        raise ValueError("observation time window differs")
    persistent = add(
        *(max(row["used_bytes"], bv[key]["used_bytes"]) for key, row in av.items())
    )
    volatile = max(am, bm)
    upper = add(persistent, volatile, K, F)
    q = max(4096, au, bu, *(row["allocation_unit"] for row in av.values()))
    floor = add(F, H, q)
    # consider all supplied free-space bookends, never a guest-only estimate
    free = min(
        av[ag]["available_bytes"],
        bv[bg]["available_bytes"],
        av[aw]["available_bytes"],
        bv[bw]["available_bytes"],
        af,
        bf,
        ap,
        bp,
    )
    result = {
        "schema": "ferry-p2-pre-a0-supplied-capacity-model-v1",
        "status": "pre-a0-supplied-model-held",
        "persistent_high_bytes": persistent,
        "volatile_high_bytes": volatile,
        "upper_bound_bytes": upper,
        "allocation_unit_bytes": q,
        "minimum_free_bytes": floor,
        "arithmetic_below_cap": upper < C,
        "observed_free_space_sufficient": free >= floor,
        "complete_coverage_verified": False,
        "physical_observer_verified": False,
        "authority": False,
        "operational_admission": False,
        "whole_host_cap_verified": False,
        "a0_ready": False,
        "profile_verified": False,
    }
    # retain a small canonical receipt rather than emitting supplied observations
    if (
        len(json.dumps(result, sort_keys=True, separators=(",", ":")).encode())
        > RECEIPT_MAX
    ):
        raise ValueError("receipt bytes exceed ceiling")
    return result
