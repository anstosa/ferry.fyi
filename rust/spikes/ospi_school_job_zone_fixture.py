#!/usr/bin/env python3
"""Emit pinned Los Angeles civil-day UTC bounds for the OSPI replay."""

from __future__ import annotations

import hashlib
import io
import sys
from datetime import date, datetime, timedelta, timezone
from zoneinfo import ZoneInfo

ZONE_KEY = "America/Los_Angeles"
EXPECTED_TZIF_BYTES = 2852
EXPECTED_TZIF_SHA256 = (
    "68977bb9ad6d186fefc6c7abd36010a66e30008dcb2d376087a41c49861e7268"
)
EXPECTED_ROW_COUNT = 6575
EXPECTED_OUTPUT_BYTES = 267_918
EXPECTED_OUTPUT_SHA256 = (
    "3fdde59123f738bf98999f20d6563df9f69e07d2d8d7d21d647c6decb9661881"
)
EXPECTED_DURATION_COUNTS = {
    82_800_000: 18,
    86_400_000: 6539,
    90_000_000: 18,
}
KNOWN_TRANSITION_DAYS = {
    "1967 spring": (
        date(1967, 4, 30),
        -84_384_000_000,
        -84_301_200_001,
        82_800_000,
    ),
    "1967 fall": (
        date(1967, 10, 29),
        -68_662_800_000,
        -68_572_800_001,
        90_000_000,
    ),
    "2022 spring": (
        date(2022, 3, 13),
        1_647_158_400_000,
        1_647_241_199_999,
        82_800_000,
    ),
    "2022 fall": (
        date(2022, 11, 6),
        1_667_718_000_000,
        1_667_807_999_999,
        90_000_000,
    ),
}
UTC_EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)


# reject invalid fixture state
def require(condition: bool, message: str) -> None:
    # fail closed on drift
    if not condition:
        raise RuntimeError(message)


# convert without floating point
def exact_epoch_millis(value: datetime) -> int:
    delta = value.astimezone(timezone.utc) - UTC_EPOCH
    require(delta.microseconds % 1000 == 0, "epoch value is not millisecond-aligned")
    return (delta.days * 86_400 + delta.seconds) * 1000 + delta.microseconds // 1000


# prove midnight is valid and unique
def local_midnight(zone: ZoneInfo, civil_day: date) -> datetime:
    fold_zero = datetime(
        civil_day.year, civil_day.month, civil_day.day, tzinfo=zone, fold=0
    )
    fold_one = datetime(
        civil_day.year, civil_day.month, civil_day.day, tzinfo=zone, fold=1
    )

    # validate both fold interpretations
    for candidate in (fold_zero, fold_one):
        roundtrip = candidate.astimezone(timezone.utc).astimezone(zone)
        require(
            roundtrip.date() == civil_day
            and roundtrip.hour == 0
            and roundtrip.minute == 0
            and roundtrip.second == 0
            and roundtrip.microsecond == 0,
            f"nonexistent midnight for {civil_day.isoformat()}",
        )

    require(
        fold_zero.utcoffset() == fold_one.utcoffset(),
        f"ambiguous midnight offset for {civil_day.isoformat()}",
    )
    require(
        fold_zero.astimezone(timezone.utc) == fold_one.astimezone(timezone.utc),
        f"ambiguous midnight instant for {civil_day.isoformat()}",
    )
    return fold_zero


# render the complete pinned calendar
def render_output(zone: ZoneInfo) -> tuple[bytes, dict[date, tuple[int, int]]]:
    lines: list[str] = []
    duration_counts: dict[int, int] = {}
    observed_transitions: dict[date, tuple[int, int]] = {}

    # cover both required year spans
    for first_year, last_year in ((1967, 1973), (2022, 2032)):
        # cover each year inclusively
        for year in range(first_year, last_year + 1):
            civil_day = date(year, 1, 1)
            stop = date(year + 1, 1, 1)

            # emit every civil day
            while civil_day < stop:
                next_day = civil_day + timedelta(days=1)
                start_ms = exact_epoch_millis(local_midnight(zone, civil_day))
                next_start_ms = exact_epoch_millis(local_midnight(zone, next_day))
                end_ms = next_start_ms - 1
                duration_ms = next_start_ms - start_ms
                require(
                    duration_ms in EXPECTED_DURATION_COUNTS,
                    f"unexpected day duration for {civil_day.isoformat()}: {duration_ms}",
                )
                duration_counts[duration_ms] = duration_counts.get(duration_ms, 0) + 1

                # retain only pinned transition witnesses
                if duration_ms != 86_400_000:
                    observed_transitions[civil_day] = (start_ms, end_ms)

                lines.append(
                    "\t".join(
                        (
                            "DAY",
                            str(civil_day.year),
                            str(civil_day.month),
                            str(civil_day.day),
                            str(start_ms),
                            str(end_ms),
                        )
                    )
                    + "\n"
                )
                civil_day = next_day

    require(len(lines) == EXPECTED_ROW_COUNT, "calendar row count drifted")
    require(duration_counts == EXPECTED_DURATION_COUNTS, "day duration counts drifted")
    return "".join(lines).encode("ascii"), observed_transitions


# validate inputs and emit rows
def main() -> None:
    require(len(sys.argv) == 2, f"usage: {sys.argv[0]} TZIF_FILE")

    # read one byte past the pin
    with open(sys.argv[1], "rb") as tzif_file:
        tzif_bytes = tzif_file.read(EXPECTED_TZIF_BYTES + 1)

    require(len(tzif_bytes) == EXPECTED_TZIF_BYTES, "TZif byte count drifted")
    require(
        hashlib.sha256(tzif_bytes).hexdigest() == EXPECTED_TZIF_SHA256,
        "TZif digest drifted",
    )
    with io.BytesIO(tzif_bytes) as tzif_file:
        zone = ZoneInfo.from_file(tzif_file, key=ZONE_KEY)

    output, observed_transitions = render_output(zone)

    # verify named spring and fall witnesses
    for name, (
        civil_day,
        expected_start_ms,
        expected_end_ms,
        expected_duration_ms,
    ) in KNOWN_TRANSITION_DAYS.items():
        observed = observed_transitions.get(civil_day)
        require(
            observed == (expected_start_ms, expected_end_ms),
            f"{name} transition bounds drifted",
        )
        require(
            observed is not None
            and observed[1] + 1 - observed[0] == expected_duration_ms,
            f"{name} transition duration drifted",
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
