#!/usr/bin/env python3
"""Validate the actual manual Supporter cleanup through the sealed registry fixture."""

from __future__ import annotations

import hashlib

from admitted_registry_dispatch_check import main as check_registry_dispatch
from current_scheduler_job_sink_check import ROOT


PINS: dict[str, str] = {
    "rust/src/jobs/admitted_supporter_action_window_cleanup.rs": "46e4ad7ecd4ebbb99df079e108b323b11fc24224e34e471bc89206394569b736",
    "rust/src/jobs/admitted_supporter_action_window_cleanup_tests.rs": "a51091e3cebc897bb2638f580990d45db679fe3777f6cd3f781393403ebcca48",
    "rust/src/jobs/supporter_provider_action_window_cleanup_async.rs": "a26b405b4e189e944bfd17c4c13e7e71724c0864303e7249868204212aa29b17",
    "rust/src/persistence/supporter_provider_action_window_cleanup_sql.rs": "b38b523be107e348ad8af6474ca5a8ead0bb5b864981ba3bcc674e63e95b9983",
}


def verify() -> None:
    """Reject drift in the admitted actor and exact existing async SQL boundary."""
    for name, expected in PINS.items():
        with (ROOT / name).open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        # any source drift invalidates this exact joined-statement composition
        if actual != expected:
            raise RuntimeError(f"unrecognized admitted cleanup source drift: {name}")


def main() -> None:
    """Run the focused registry composition that owns acquisition and finish fixtures."""
    verify()
    check_registry_dispatch()
    verify()
    print(
        "actual admitted Supporter action-window cleanup: 7 tests/profile "
        "(manual committed run, exact existing SQL, no physical effects)"
    )


if __name__ == "__main__":
    main()
