#!/usr/bin/env python3
"""Emit pinned UTC-offset intervals for the OSPI school-window replay."""

from __future__ import annotations

import hashlib
import io
import os
import stat
import struct
import sys
from datetime import datetime, timezone
from itertools import pairwise
from zoneinfo import ZoneInfo

START_SECONDS = -157_766_400
END_SECONDS_EXCLUSIVE = 2_082_758_400
EXPECTED_ROW_COUNT = 289
EXPECTED_OUTPUT_BYTES = 17_173
EXPECTED_OUTPUT_SHA256 = (
    "6a732f79b7183f6780b282fc40ca52591ea0ba62cdbd01b3a06c323d6f2fdd08"
)
ZONE_SPECS = (
    (
        "America/Los_Angeles",
        2_852,
        "68977bb9ad6d186fefc6c7abd36010a66e30008dcb2d376087a41c49861e7268",
        186,
        b"\nPST8PDT,M3.2.0,M11.1.0\n",
        143,
        True,
    ),
    (
        "America/New_York",
        3_552,
        "e9ed07d7bee0c76a9d442d091ef1f01668fee7c4f26014c0a868b19fe6c18a95",
        236,
        b"\nEST5EDT,M3.2.0,M11.1.0\n",
        143,
        True,
    ),
    (
        "Pacific/Kiritimati",
        224,
        "8589353a8cfe2e3d4fb9909b355d96248bce2ed0b04b0ab6bbaddc6f567edcd4",
        3,
        b"\n<+14>-14\n",
        3,
        False,
    ),
)
KNOWN_TRANSITIONS = {
    ("America/Los_Angeles", 1_647_165_600): (-28_800, -25_200),
    ("America/Los_Angeles", 1_667_725_200): (-25_200, -28_800),
    ("America/New_York", 1_647_154_800): (-18_000, -14_400),
    ("America/New_York", 1_667_714_400): (-14_400, -18_000),
    ("Pacific/Kiritimati", 788_868_000): (-36_000, 50_400),
}


# reject invalid fixture state
def require(condition: bool, message: str) -> None:
    # fail closed on drift
    if not condition:
        raise RuntimeError(message)


# read one exact regular TZif file
def read_tzif(zones_root: str, zone_key: str, expected_bytes: int) -> bytes:
    path = os.path.join(zones_root, *zone_key.split("/"))
    flags = os.O_RDONLY | os.O_CLOEXEC

    # reject a final symlink when supported
    if hasattr(os, "O_NOFOLLOW"):
        flags |= os.O_NOFOLLOW

    descriptor = os.open(path, flags)
    try:
        metadata = os.fstat(descriptor)
        require(stat.S_ISREG(metadata.st_mode), f"{zone_key} is not a regular file")
        require(
            metadata.st_size == expected_bytes,
            f"{zone_key} physical byte count drifted",
        )

        chunks: list[bytes] = []
        remaining = expected_bytes + 1

        # bound reads to one byte past the pin
        while remaining > 0:
            chunk = os.read(descriptor, remaining)

            # stop only at physical EOF
            if not chunk:
                break

            chunks.append(chunk)
            remaining -= len(chunk)
    finally:
        os.close(descriptor)

    tzif_bytes = b"".join(chunks)
    require(len(tzif_bytes) == expected_bytes, f"{zone_key} TZif byte count drifted")
    return tzif_bytes


# decode one bounded TZif header
def parse_header(tzif_bytes: bytes, offset: int) -> tuple[bytes, tuple[int, ...]]:
    header_bytes = 44
    require(offset + header_bytes <= len(tzif_bytes), "truncated TZif header")
    magic, version, *counts = struct.unpack_from(">4s c 15x 6I", tzif_bytes, offset)
    require(magic == b"TZif", "invalid TZif magic")
    require(version in (b"2", b"3", b"4"), "TZif v2 or newer required")
    return version, tuple(counts)


# calculate one TZif data block length
def block_size(counts: tuple[int, ...], time_bytes: int) -> int:
    require(len(counts) == 6, "invalid TZif count tuple")
    isut_count, isstd_count, leap_count, transition_count, type_count, char_count = (
        counts
    )
    require(type_count > 0, "TZif contains no local-time types")
    require(isut_count in (0, type_count), "invalid TZif UT indicator count")
    require(isstd_count in (0, type_count), "invalid TZif standard indicator count")
    return (
        transition_count * time_bytes
        + transition_count
        + type_count * 6
        + char_count
        + leap_count * (time_bytes + 4)
        + isstd_count
        + isut_count
    )


# extract exact signed 64-bit transition seconds
def parse_v2_transitions(tzif_bytes: bytes) -> tuple[tuple[int, ...], bytes]:
    _, v1_counts = parse_header(tzif_bytes, 0)
    second_header_offset = 44 + block_size(v1_counts, 4)
    _, v2_counts = parse_header(tzif_bytes, second_header_offset)
    transition_count = v2_counts[3]
    transition_offset = second_header_offset + 44
    second_block_end = transition_offset + block_size(v2_counts, 8)
    require(second_block_end <= len(tzif_bytes), "truncated TZif v2 data block")

    transitions = struct.unpack_from(
        f">{transition_count}q", tzif_bytes, transition_offset
    )

    # require a strictly ordered table
    for previous, current in pairwise(transitions):
        require(previous < current, "unordered TZif transition table")

    return transitions, tzif_bytes[second_block_end:]


# resolve one exact UTC offset through stdlib zoneinfo
def offset_at(zone: ZoneInfo, epoch_seconds: int) -> int:
    instant = datetime.fromtimestamp(epoch_seconds, timezone.utc)
    offset = instant.astimezone(zone).utcoffset()
    require(offset is not None, "zone offset is unavailable")
    require(offset.microseconds == 0, "subsecond UTC offset is unsupported")
    return offset.days * 86_400 + offset.seconds


# collect all exact offset-changing transition boundaries
def offset_boundaries(
    zone_key: str,
    zone: ZoneInfo,
    transitions: tuple[int, ...],
    require_explicit_end: bool,
) -> list[int]:
    require(transitions, f"{zone_key} has no transition table")

    # prove recurring zones are explicit past the fixture end
    if require_explicit_end:
        require(
            transitions[-1] >= END_SECONDS_EXCLUSIVE,
            f"{zone_key} transition table does not cover the fixture end",
        )

    boundaries = [START_SECONDS]
    current_offset = offset_at(zone, START_SECONDS)

    # inspect every exact TZif transition in the fixture range
    for transition in transitions:
        # ignore source transitions outside the half-open range
        if transition <= START_SECONDS or transition >= END_SECONDS_EXCLUSIVE:
            continue

        before_offset = offset_at(zone, transition - 1)
        after_offset = offset_at(zone, transition)
        require(
            before_offset == current_offset,
            f"{zone_key} offset drifted before {transition}",
        )

        # omit abbreviation-only transitions
        if after_offset == before_offset:
            continue

        boundaries.append(transition)
        current_offset = after_offset

    require(
        current_offset == offset_at(zone, END_SECONDS_EXCLUSIVE - 1),
        f"{zone_key} offset drifted at the fixture end",
    )
    boundaries.append(END_SECONDS_EXCLUSIVE)
    return boundaries


# render one zone as contiguous half-open intervals
def render_zone(zone_key: str, zone: ZoneInfo, boundaries: list[int]) -> bytes:
    lines: list[str] = []
    cursor = START_SECONDS

    # emit every adjacent boundary pair
    for start_seconds, end_seconds in pairwise(boundaries):
        require(start_seconds == cursor, f"{zone_key} interval gap detected")
        require(end_seconds > start_seconds, f"{zone_key} empty interval detected")
        offset_seconds = offset_at(zone, start_seconds)
        require(
            offset_seconds == offset_at(zone, end_seconds - 1),
            f"{zone_key} interval contains an unrecorded offset transition",
        )
        lines.append(
            "\t".join(
                (
                    "OFFSET",
                    zone_key,
                    str(start_seconds * 1000),
                    str(end_seconds * 1000),
                    str(offset_seconds),
                )
            )
            + "\n"
        )
        cursor = end_seconds

    require(cursor == END_SECONDS_EXCLUSIVE, f"{zone_key} interval tail missing")
    return "".join(lines).encode("ascii")


# validate known offset-changing transition witnesses
def validate_witnesses(zones: dict[str, ZoneInfo]) -> None:
    # check modern DST and the Kiritimati date-line jump
    for (zone_key, transition), expected_offsets in KNOWN_TRANSITIONS.items():
        zone = zones[zone_key]
        observed_offsets = (
            offset_at(zone, transition - 1),
            offset_at(zone, transition),
        )
        require(
            observed_offsets == expected_offsets,
            f"{zone_key} known transition drifted at {transition}",
        )

    require(
        KNOWN_TRANSITIONS[("Pacific/Kiritimati", 788_868_000)][1]
        - KNOWN_TRANSITIONS[("Pacific/Kiritimati", 788_868_000)][0]
        == 86_400,
        "Kiritimati date-line jump is not 24 hours",
    )


# validate inputs and emit the complete pinned fixture
def main() -> None:
    require(len(sys.argv) == 2, f"usage: {sys.argv[0]} ZONES_ROOT")
    output_parts: list[bytes] = []
    zones: dict[str, ZoneInfo] = {}

    # load each fixed zone from the caller's mounted root
    for (
        zone_key,
        expected_bytes,
        expected_sha256,
        expected_transition_count,
        expected_footer,
        expected_rows,
        require_explicit_end,
    ) in ZONE_SPECS:
        tzif_bytes = read_tzif(sys.argv[1], zone_key, expected_bytes)
        require(
            hashlib.sha256(tzif_bytes).hexdigest() == expected_sha256,
            f"{zone_key} TZif digest drifted",
        )
        transitions, footer = parse_v2_transitions(tzif_bytes)
        require(
            len(transitions) == expected_transition_count,
            f"{zone_key} transition count drifted",
        )
        require(footer == expected_footer, f"{zone_key} POSIX footer drifted")

        with io.BytesIO(tzif_bytes) as tzif_file:
            zone = ZoneInfo.from_file(tzif_file, key=zone_key)

        zones[zone_key] = zone
        boundaries = offset_boundaries(
            zone_key, zone, transitions, require_explicit_end
        )
        require(
            len(boundaries) - 1 == expected_rows,
            f"{zone_key} output row count drifted",
        )
        output_parts.append(render_zone(zone_key, zone, boundaries))

    validate_witnesses(zones)
    output = b"".join(output_parts)
    require(
        output.count(b"\n") == EXPECTED_ROW_COUNT,
        "total output row count drifted",
    )
    require(len(output) == EXPECTED_OUTPUT_BYTES, "output byte count drifted")
    require(
        hashlib.sha256(output).hexdigest() == EXPECTED_OUTPUT_SHA256,
        "output digest drifted",
    )
    sys.stdout.buffer.write(output)


# run only as a script
if __name__ == "__main__":
    main()
