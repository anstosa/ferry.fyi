"""Closed transport decoder for an untrusted one-row diagnostic result."""

from dataclasses import dataclass, field
from enum import StrEnum


class WireRejected(ValueError):
    """Reject without exposing any captured process bytes."""


class Category(StrEnum):
    """Exact categories supported by the separately held guardian image."""

    EXACT = "exact"
    NAMED_PATH = "named-path"
    ANCESTOR_POLICY = "ancestor-policy"
    LEAF_POLICY = "leaf-policy"
    LITERAL_READ = "literal-read"
    LITERAL_UNSAFE = "literal-unsafe"
    KNOWN_RELATIVE = "unsafe-literal-known-relative"
    LITERAL_MISMATCH = "literal-mismatch"


@dataclass(frozen=True)
class DecodedShape:
    """A wire category never establishes scope, authorization, or readiness."""

    category: Category
    row: int = field(default=56, init=False)
    installed_observation: bool = field(default=False, init=False)
    execution_authorized: bool = field(default=False, init=False)
    a0_ready: bool = field(default=False, init=False)
    historical_cause_proven: bool = field(default=False, init=False)


class GuardianHold(StrEnum):
    """A terminal non-category result is observable only without child bytes."""

    INPUT = "input"
    CUSTODY = "custody"
    WORK = "work"
    CLEANUP = "cleanup"
    RESULT = "result"


_EXIT_HOLDS = {
    71: GuardianHold.INPUT,
    72: GuardianHold.CUSTODY,
    73: GuardianHold.WORK,
    74: GuardianHold.CLEANUP,
    75: GuardianHold.RESULT,
}
_WIRE = {
    (
        f"D1|row=56|category={category.value}"
        "|authority=0|ready=0|content=0|installed=1\n"
    ).encode("ascii"): category
    for category in Category
}


def decode_guarded_shape(
    *, stdout: bytes, stderr: bytes, exit_code: int
) -> DecodedShape | GuardianHold:
    """Accept exact bytes and correlated exit status, without trusting origin."""
    # the parent must separately prove how, where and with what approval it launched
    if (
        type(stdout) is not bytes
        or type(stderr) is not bytes
        or type(exit_code) is not int
    ):
        raise WireRejected("transport result types")
    if stderr or len(stdout) > 192:
        raise WireRejected("transport result bounds")
    # an actual guardian hold releases no candidate record
    if exit_code in _EXIT_HOLDS and not stdout:
        return _EXIT_HOLDS[exit_code]
    # do not interpret signals, mixed stdout with holds, or arbitrary exit codes
    if exit_code != 0:
        raise WireRejected("transport terminal mismatch")
    category = _WIRE.get(stdout)
    if category is None:
        raise WireRejected("transport record shape")
    return DecodedShape(category)
