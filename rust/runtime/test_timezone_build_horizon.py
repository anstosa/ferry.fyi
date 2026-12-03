#!/usr/bin/env python3
"""Focused tests for the Rust Pacific table build-horizon generator."""

import datetime
import hashlib
import runpy
import tempfile
import unittest
from pathlib import Path

DIRECTORY = Path(__file__).resolve().parent
ROOT = DIRECTORY.parents[1]
HORIZON = runpy.run_path(str(DIRECTORY / "timezone_build_horizon.py"))
UTC = datetime.timezone.utc


class TimezoneBuildHorizonTests(unittest.TestCase):
    """Lock source approval, calendar math, and future TZif continuation."""

    def test_resolves_replayable_epoch_in_utc(self) -> None:
        """Use the standard epoch without ambient timezone interpretation."""
        instant, source = HORIZON["resolve_build_instant"](
            {"SOURCE_DATE_EPOCH": "1796083200"}
        )
        self.assertEqual(instant, datetime.datetime(2026, 12, 1, tzinfo=UTC))
        self.assertEqual(source, "SOURCE_DATE_EPOCH")

    def test_rejects_non_integral_source_epoch(self) -> None:
        """Reject values whose spelling does not identify one exact second."""
        with self.assertRaisesRegex(RuntimeError, "unsigned integral seconds"):
            HORIZON["parse_source_date_epoch"]("1796083200.0")

    def test_advances_two_calendar_years_across_leap_year(self) -> None:
        """Count calendar anniversaries rather than a fixed 730-day duration."""
        start = datetime.datetime(2035, 3, 1, 12, tzinfo=UTC)
        required = HORIZON["add_calendar_years"](start)
        self.assertEqual(required, datetime.datetime(2037, 3, 1, 12, tzinfo=UTC))
        self.assertEqual((required - start).days, 731)

    def test_clamps_leap_day_to_target_february(self) -> None:
        """Give February 29 builds one unambiguous common-year anniversary."""
        start = datetime.datetime(2028, 2, 29, 6, 30, tzinfo=UTC)
        self.assertEqual(
            HORIZON["add_calendar_years"](start),
            datetime.datetime(2030, 2, 28, 6, 30, tzinfo=UTC),
        )

    def test_uses_checked_in_table_while_it_covers_two_years(self) -> None:
        """Preserve the reviewed source and all of its existing boundary pins."""
        with tempfile.TemporaryDirectory() as temporary:
            selected = HORIZON["prepare_build_transition_source"](
                Path(temporary) / "generated" / "refresh_window_transitions.rs",
                {},
                now=datetime.datetime(2035, 12, 31, 23, 59, 59, tzinfo=UTC),
            )
        self.assertEqual(selected, HORIZON["TRANSITION_SOURCE"])

    def test_january_2036_build_extends_past_exclusive_edge(self) -> None:
        """Generate rather than fail when the anniversary reaches the old range end."""
        with tempfile.TemporaryDirectory() as temporary:
            selected = HORIZON["prepare_build_transition_source"](
                Path(temporary) / "generated" / "refresh_window_transitions.rs",
                {},
                now=datetime.datetime(2036, 1, 1, tzinfo=UTC),
            )
            _, end_millis, _, _ = HORIZON["approved_table"](
                selected,
                expected_sha256=hashlib.sha256(selected.read_bytes()).hexdigest(),
            )
        self.assertEqual(end_millis, 2_145_916_800_001)

    def test_future_build_materializes_actual_2038_transition(self) -> None:
        """Read the TZif continuation and emit its next DST transition explicitly."""
        with tempfile.TemporaryDirectory() as temporary:
            selected = HORIZON["prepare_build_transition_source"](
                Path(temporary) / "generated" / "refresh_window_transitions.rs",
                {},
                now=datetime.datetime(2036, 7, 1, tzinfo=UTC),
            )
            source = selected.read_text()
        self.assertIn("    (2152173600, -25200),", source)
        self.assertIn(f"source sha256: {HORIZON['APPROVED_TZIF_SHA256']}", source)

    def test_future_table_retains_next_boundary_context(self) -> None:
        """Keep source-backed transition context just beyond the admitted horizon."""
        with tempfile.TemporaryDirectory() as temporary:
            selected = HORIZON["prepare_build_transition_source"](
                Path(temporary) / "generated" / "refresh_window_transitions.rs",
                {},
                now=datetime.datetime(2036, 3, 13, 12, tzinfo=UTC),
            )
            _, end_millis, _, transitions = HORIZON["approved_table"](
                selected,
                expected_sha256=hashlib.sha256(selected.read_bytes()).hexdigest(),
            )
        self.assertGreater(2_152_173_600_000, end_millis)
        self.assertIn((2_152_173_600, -25_200), transitions)

    def test_future_generation_is_reproducible(self) -> None:
        """Produce identical source bytes from one UTC epoch and one TZif input."""
        environment = {"SOURCE_DATE_EPOCH": "2098483200"}
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            first = HORIZON["prepare_build_transition_source"](
                root / "first" / "refresh_window_transitions.rs", environment
            )
            second = HORIZON["prepare_build_transition_source"](
                root / "second" / "refresh_window_transitions.rs", environment
            )
            self.assertEqual(first.read_bytes(), second.read_bytes())

    def test_rejects_a_falsely_extended_checked_in_range(self) -> None:
        """Do not let an edited end constant impersonate additional TZif rules."""
        approved = HORIZON["TRANSITION_SOURCE"].read_text()
        extended = approved.replace("2145916800000", "2208988800000")
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "refresh_window_transitions.rs"
            source.write_text(extended)
            with self.assertRaisesRegex(
                RuntimeError, "not the approved generated table"
            ):
                HORIZON["approved_table"](source)

    def test_future_build_fails_closed_without_approved_tzif(self) -> None:
        """Refuse a generated horizon when its source bytes are unavailable."""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            with self.assertRaisesRegex(RuntimeError, "TZif source is unavailable"):
                HORIZON["prepare_build_transition_source"](
                    root / "generated" / "refresh_window_transitions.rs",
                    {},
                    now=datetime.datetime(2036, 7, 1, tzinfo=UTC),
                    tzif_source=root / "missing-zoneinfo",
                )

    def test_container_requires_epoch_in_rust_layer_cache_key(self) -> None:
        """Bind the optimized container build layer to one explicit UTC epoch."""
        source = (ROOT / "Dockerfile").read_text()
        rust_stage = source.split("FROM rust:1.97.1-bookworm AS rust-native", 1)[1]
        rust_stage = rust_stage.split("FROM node:24-bookworm-slim AS rust-runtime", 1)[
            0
        ]
        self.assertIn("ARG SOURCE_DATE_EPOCH", rust_stage)
        self.assertIn(
            'case "$SOURCE_DATE_EPOCH" in ""|*[!0-9]*) exit 1;; esac',
            rust_stage,
        )
        self.assertIn("export SOURCE_DATE_EPOCH", rust_stage)

    def test_rust_candidate_supplies_one_epoch_to_container(self) -> None:
        """Capture one build instant for the Rust layer and its standalone receipt."""
        workflow = (ROOT / ".github/workflows/rust-candidate.yml").read_text()
        self.assertEqual(workflow.count('SOURCE_DATE_EPOCH="$(date -u +%s)"'), 1)
        self.assertEqual(
            workflow.count('--build-arg SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH}"'),
            1,
        )
        self.assertIn(
            'echo "source_date_epoch=${SOURCE_DATE_EPOCH}" >> "$GITHUB_OUTPUT"',
            workflow,
        )
        self.assertIn(
            "OCI_SOURCE_DATE_EPOCH: ${{ steps.build_oci.outputs.source_date_epoch }}",
            workflow,
        )
        self.assertIn("\"${OCI_SOURCE_DATE_EPOCH}\" <<'PY'", workflow)
        self.assertIn("source_date_epoch = sys.argv[5]", workflow)
        self.assertIn('"source_date_epoch": source_date_epoch,', workflow)


# run only as a direct focused unit test
if __name__ == "__main__":
    unittest.main()
