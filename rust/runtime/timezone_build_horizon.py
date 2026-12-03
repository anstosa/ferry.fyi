#!/usr/bin/env python3
"""Select or generate a Rust Pacific table covering two build-date calendar years."""

import datetime
import hashlib
import os
import re
import tempfile
from collections.abc import Mapping, Sequence
from itertools import pairwise
from pathlib import Path
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

DIRECTORY = Path(__file__).resolve().parent
ROOT = DIRECTORY.parents[1]
TRANSITION_SOURCE = ROOT / "rust/src/ssr/refresh_window_transitions.rs"
TZIF_SOURCE = Path("/usr/share/zoneinfo/America/Los_Angeles")
APPROVED_TRANSITION_SOURCE_SHA256 = (
    "7958a9024503d6526abcfca4086139405da467f1b20bbc840c213fc82bd8a3bc"
)
APPROVED_TZIF_SHA256 = (
    "68977bb9ad6d186fefc6c7abd36010a66e30008dcb2d376087a41c49861e7268"
)
MINIMUM_CALENDAR_YEARS = 2
SCAN_SECONDS = 6 * 60 * 60
BOUNDARY_CONTEXT_SECONDS = 24 * 60 * 60
PACIFIC_OFFSETS = (-28_800, -25_200)
UTC = datetime.timezone.utc
START_PATTERN = re.compile(
    rb"^pub const REVIEWED_START_MILLIS: i64 = ([0-9]+);$", re.MULTILINE
)
END_PATTERN = re.compile(
    rb"^pub const REVIEWED_END_MILLIS: i64 = ([0-9]+);$", re.MULTILINE
)
BASE_PATTERN = re.compile(
    rb"^pub\(super\) const BASE_OFFSET_SECONDS: i32 = (-?[0-9]+);$", re.MULTILINE
)
TRANSITION_PATTERN = re.compile(rb"^    \((-?[0-9]+), (-?[0-9]+)\),$", re.MULTILINE)


def parse_source_date_epoch(value: str) -> datetime.datetime:
    """Parse the reproducible-build epoch as one integral UTC second."""
    # reject alternate spellings that could obscure the recorded build instant
    if not value or not value.isascii() or not value.isdecimal():
        raise RuntimeError("SOURCE_DATE_EPOCH must be unsigned integral seconds")
    try:
        return datetime.datetime.fromtimestamp(int(value), UTC)
    except (OverflowError, OSError, ValueError) as error:
        raise RuntimeError("SOURCE_DATE_EPOCH is outside the UTC calendar") from error


def resolve_build_instant(
    environment: Mapping[str, str] | None = None,
    *,
    now: datetime.datetime | None = None,
) -> tuple[datetime.datetime, str]:
    """Resolve one replayable UTC instant and identify its source."""
    values = os.environ if environment is None else environment
    source_epoch = values.get("SOURCE_DATE_EPOCH")
    # prefer the standard reproducible-build input when the caller supplies it
    if source_epoch is not None:
        return parse_source_date_epoch(source_epoch), "SOURCE_DATE_EPOCH"
    instant = datetime.datetime.now(UTC) if now is None else now
    # require an explicit zone before normalizing the fallback clock
    if instant.tzinfo is None or instant.utcoffset() is None:
        raise RuntimeError("build clock must identify its UTC offset")
    return instant.astimezone(UTC).replace(microsecond=0), "UTC system clock"


def add_calendar_years(
    instant: datetime.datetime, years: int = MINIMUM_CALENDAR_YEARS
) -> datetime.datetime:
    """Advance a UTC instant by calendar years, clamping leap day to February 28."""
    try:
        return instant.replace(year=instant.year + years)
    except ValueError:
        # only leap day lacks a same-numbered day in the target common year
        return instant.replace(year=instant.year + years, month=2, day=28)


def exact_millis(instant: datetime.datetime) -> int:
    """Convert an aware UTC instant to an exact integral millisecond floor."""
    epoch = datetime.datetime(1970, 1, 1, tzinfo=UTC)
    delta = instant.astimezone(UTC) - epoch
    return delta.days * 86_400_000 + delta.seconds * 1_000 + delta.microseconds // 1_000


def one_match(pattern: re.Pattern[bytes], data: bytes, label: str) -> int:
    """Read one unambiguous integer from the generated Rust source."""
    matches = pattern.findall(data)
    # reject missing or duplicate generated declarations
    if len(matches) != 1:
        raise RuntimeError(f"approved Pacific transition source has no unique {label}")
    return int(matches[0])


def approved_table(
    source: Path = TRANSITION_SOURCE,
    *,
    expected_sha256: str = APPROVED_TRANSITION_SOURCE_SHA256,
) -> tuple[int, int, int, list[tuple[int, int]]]:
    """Parse only the checked-in table reviewed against the pinned TZif input."""
    data = source.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    # prevent a hand-edited end constant from impersonating additional source rules
    if digest != expected_sha256:
        raise RuntimeError(
            f"Pacific transition source is not the approved generated table: {source}"
        )
    start_millis = one_match(START_PATTERN, data, "range start")
    end_millis = one_match(END_PATTERN, data, "range end")
    baseline = one_match(BASE_PATTERN, data, "baseline offset")
    transitions = [
        (int(epoch), int(offset)) for epoch, offset in TRANSITION_PATTERN.findall(data)
    ]
    # retain the reviewed two-offset pacific domain
    if (
        baseline not in PACIFIC_OFFSETS
        or not transitions
        or any(offset not in PACIFIC_OFFSETS for _, offset in transitions)
        or any(left[0] >= right[0] for left, right in pairwise(transitions))
    ):
        raise RuntimeError("approved Pacific transition rows are invalid")
    return start_millis, end_millis, baseline, transitions


def approved_zone(tzif_source: Path = TZIF_SOURCE) -> ZoneInfo:
    """Load the exact trusted TZif bytes whose continuation may extend the table."""
    try:
        data = tzif_source.read_bytes()
    except OSError as error:
        raise RuntimeError(
            f"Pacific TZif source is unavailable: {tzif_source}"
        ) from error
    # fail closed until changed iana bytes receive pin review
    if hashlib.sha256(data).hexdigest() != APPROVED_TZIF_SHA256:
        raise RuntimeError(f"Pacific TZif source is not approved: {tzif_source}")
    try:
        with tzif_source.open("rb") as handle:
            return ZoneInfo.from_file(handle, key="America/Los_Angeles")
    except (OSError, ValueError, ZoneInfoNotFoundError) as error:
        raise RuntimeError(f"Pacific TZif source is invalid: {tzif_source}") from error


def offset_at(zone: ZoneInfo, epoch_seconds: int) -> int:
    """Read one whole-second UTC offset from the approved TZif authority."""
    offset = (
        datetime.datetime.fromtimestamp(epoch_seconds, UTC).astimezone(zone).utcoffset()
    )
    # reject malformed zone observations rather than guessing an offset
    if offset is None or offset.microseconds != 0:
        raise RuntimeError("Pacific TZif returned no whole-second offset")
    seconds = int(offset.total_seconds())
    # keep the reviewed modern pacific offset domain
    if seconds not in PACIFIC_OFFSETS:
        raise RuntimeError(f"Pacific TZif returned an unexpected offset: {seconds}")
    return seconds


def first_changed_second(
    zone: ZoneInfo, lower: int, upper: int, current_offset: int
) -> int:
    """Find the first source second whose offset differs inside one scan interval."""
    # narrow the monotonic single-transition interval to one exact second
    while lower + 1 < upper:
        middle = lower + (upper - lower) // 2
        # retain the current side until the first changed second is isolated
        if offset_at(zone, middle) == current_offset:
            lower = middle
        else:
            upper = middle
    return upper


def source_transitions(
    zone: ZoneInfo, start_seconds: int, end_seconds: int
) -> tuple[int, list[tuple[int, int]]]:
    """Materialize every approved-source transition in the half-open UTC range."""
    cursor = start_seconds - 1
    last = end_seconds - 1
    current_offset = offset_at(zone, cursor)
    baseline = current_offset
    transitions = []
    # scan pinned pacific intervals with one change
    while cursor < last:
        probe = min(cursor + SCAN_SECONDS, last)
        probe_offset = offset_at(zone, probe)
        # advance quickly while the source offset remains unchanged
        if probe_offset == current_offset:
            cursor = probe
            continue
        changed = first_changed_second(zone, cursor, probe, current_offset)
        next_offset = offset_at(zone, changed)
        transitions.append((changed, next_offset))
        cursor = changed
        current_offset = next_offset
    return baseline, transitions


def generated_projection(
    start_millis: int,
    end_millis: int,
    baseline: int,
    transitions: Sequence[tuple[int, int]],
) -> str:
    """Render a deterministic scratch-only Rust projection from approved TZif bytes."""
    lines = [
        "// @generated at build time from the pinned America/Los_Angeles TZif continuation.",
        f"// source sha256: {APPROVED_TZIF_SHA256}; do not edit manually.",
        "",
        f"pub(super) const BASE_OFFSET_SECONDS: i32 = {baseline};",
        f"pub const REVIEWED_START_MILLIS: i64 = {start_millis};",
        f"pub const REVIEWED_END_MILLIS: i64 = {end_millis};",
        "",
        "pub(super) const TRANSITIONS: &[(i64, i32)] = &[",
    ]
    # emit exact source transitions without extrapolation
    for epoch, offset in transitions:
        lines.append(f"    ({epoch}, {offset}),")
    lines.extend(["];", ""])
    return "\n".join(lines)


def prepare_build_transition_source(
    output: Path,
    environment: Mapping[str, str] | None = None,
    *,
    now: datetime.datetime | None = None,
    tzif_source: Path = TZIF_SOURCE,
) -> Path:
    """Use the pinned table when sufficient or extend it in scratch from trusted TZif."""
    build_instant, source_label = resolve_build_instant(environment, now=now)
    required_through = add_calendar_years(build_instant)
    required_millis = exact_millis(required_through)
    start_millis, approved_end, approved_baseline, approved_transitions = (
        approved_table()
    )
    # preserve the reviewed checked-in source whenever its exclusive range is sufficient
    if approved_end > required_millis:
        print(
            "Pacific timezone build horizon: "
            f"source={source_label}; build={build_instant.isoformat()}; "
            f"required-through={required_through.isoformat()}; "
            f"reviewed-before={datetime.datetime.fromtimestamp(approved_end / 1_000, UTC).isoformat()}; "
            "table=checked-in",
            flush=True,
        )
        return TRANSITION_SOURCE
    zone = approved_zone(tzif_source)
    # one millisecond beyond the anniversary makes the generated end strictly exclusive
    generated_end = required_millis + 1
    # retain source context for the next cache boundary
    scan_end_seconds = (generated_end + 999) // 1_000 + BOUNDARY_CONTEXT_SECONDS
    baseline, transitions = source_transitions(
        zone, start_millis // 1_000, scan_end_seconds
    )
    # require the trusted source to reproduce every previously reviewed historical row
    if (
        baseline != approved_baseline
        or transitions[: len(approved_transitions)] != approved_transitions
    ):
        raise RuntimeError(
            "Pacific TZif no longer reproduces the approved transition prefix"
        )
    # never replace another build's selected source
    if output.exists():
        raise RuntimeError(f"Pacific transition output already exists: {output}")
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(
        generated_projection(start_millis, generated_end, baseline, transitions),
        encoding="ascii",
        newline="\n",
    )
    print(
        "Pacific timezone build horizon: "
        f"source={source_label}; build={build_instant.isoformat()}; "
        f"required-through={required_through.isoformat()}; "
        f"reviewed-before={datetime.datetime.fromtimestamp(generated_end / 1_000, UTC).isoformat()}; "
        f"table=generated; tzif-sha256={APPROVED_TZIF_SHA256}",
        flush=True,
    )
    return output


# validate or generate only when invoked as a direct build check
if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="ferry-pacific-horizon-") as temporary:
        prepare_build_transition_source(
            Path(temporary) / "refresh_window_transitions.rs"
        )
