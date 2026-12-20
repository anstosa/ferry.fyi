"""Regression tests for private shadow-trial accounting and blind sampling."""

import hashlib
import json
import runpy
import subprocess
import sys
import tempfile
import unittest
from copy import deepcopy
from pathlib import Path

REPORT = runpy.run_path(str(Path(__file__).resolve().parents[2] / "scripts/report-camera-shadow-trial.py"))
CAMERA = "9166"
RUN = "1" * 32
LANE = "camera-lane-1"
GENERATION = "a" * 32


# construct inert manifest-listed files without calling any external provider
def make_frame(history, run_id=RUN, source_bytes=b"source"):
    folder = history / run_id
    folder.mkdir(mode=0o700)
    image = {
        "cameraId": CAMERA,
        "disposition": "submitted",
        "dimensions": {"width": 5, "height": 4, "sourceWidth": 10, "sourceHeight": 8, "laneIds": [LANE]},
        "error": None,
    }
    # retain independent exact source and model-prepared identities
    for kind, tag, data in (("source", "2", source_bytes), ("prepared", "3", b"prepared")):
        path = folder / (tag * 32)
        path.write_bytes(data)
        path.chmod(0o600)
        image[kind] = {"artifactId": path.name, "kind": kind, "contentType": "image/png",
                       "sha256": hashlib.sha256(data).hexdigest(), "size": len(data)}
    run = {
        "runId": run_id,
        "startedAt": 1_796_583_200_000,
        "status": "completed",
        "error": None,
        "images": [image],
        "stateJson": json.dumps({"cameras": {CAMERA: {
            "checkedAt": 1_796_583_201_000,
            "error": None,
            "result": {"lanes": [{"laneId": LANE, "occupancyState": "low"}]},
        }}}),
    }
    return run, image


# construct complete canonical server labels for the frozen lane order
def make_review(run, image):
    return {"generation": GENERATION, "runId": run["runId"], "cameraId": image["cameraId"],
            "sourceSha256": image["source"]["sha256"], "preparedSha256": image["prepared"]["sha256"],
            "runStartedAt": run["startedAt"], "reviewedAt": "2026-12-13T12:00:00.000Z",
            "labels": [{"laneId": lane, "humanOccupancy": "low"} for lane in image["dimensions"]["laneIds"]]}


# derive the filename independently of the reporter's validation
def write_review(directory, frame):
    identity = [frame[field] for field in ("generation", "cameraId", "sourceSha256", "preparedSha256")]
    key = hashlib.sha256(json.dumps(identity, separators=(",", ":")).encode()).hexdigest()
    path = directory / f"{key}.json"
    path.write_text(json.dumps(frame))
    path.chmod(0o600)
    return path


class TrialReportTests(unittest.TestCase):
    # server-saved frames score against immutable evidence without a browser export
    def test_server_saved_reviews_are_loaded_and_identity_checked(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            history = root / "history"
            history.mkdir(mode=0o700)
            run, image = make_frame(history)
            frame = make_review(run, image)
            reviews = root / "human-reviews"
            reviews.mkdir(mode=0o700)
            path = write_review(reviews, frame)
            index = {"generation": GENERATION, "runs": [run]}
            envelope = REPORT["read_server_labels"](root, index)
            result = REPORT["score_labels"](history, index, envelope)
            self.assertEqual(result["exactOccupancy"], 1)
            path.rename(reviews / ("0" * 64 + ".json"))
            with self.assertRaises(ValueError):
                REPORT["read_server_labels"](root, index)

    # reject even digest-named sidecars when their full review provenance is invalid
    def test_server_labels_reject_malformed_or_partial_sidecars(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            history = root / "history"
            history.mkdir(mode=0o700)
            run, image = make_frame(history)
            image["dimensions"]["laneIds"].append("camera-lane-2")
            frame = make_review(run, image)
            index = {"generation": GENERATION, "runs": [run]}
            reviews = root / "human-reviews"
            reviews.mkdir(mode=0o700)
            first, second = frame["labels"]
            cases = {
                "partial": {"labels": [first]},
                "duplicate lane": {"labels": [first, first]},
                "unknown lane": {"labels": [first, dict(second, laneId="unknown")]},
                "noncanonical lane order": {"labels": [second, first]},
                "invalid occupancy": {"labels": [first, dict(second, humanOccupancy="mid")]},
                "extra label field": {"labels": [first, dict(second, modelOccupancy="low")]},
                "extra frame field": {"modelOccupancy": "low"},
                "nonstring camera identity": {"cameraId": int(CAMERA)},
                "stale generation": {"generation": "b" * 32},
                "unknown run": {"runId": "4" * 32},
                "wrong time": {"runStartedAt": run["startedAt"] + 1},
                "wrong time type": {"runStartedAt": float(run["startedAt"])},
                "invalid ISO date": {"reviewedAt": "2026-02-30T12:00:00.000Z"},
                "invalid ISO shape": {"reviewedAt": "2026-12-13T99:00:00.000Z"},
                "mismatched source": {"sourceSha256": "e" * 64},
                "mismatched prepared": {"preparedSha256": "f" * 64},
            }
            # recreate the correct digest so filename validation cannot mask the other checks
            for label, changes in cases.items():
                with self.subTest(label=label):
                    path = write_review(reviews, dict(frame, **changes))
                    try:
                        with self.assertRaises(ValueError):
                            REPORT["read_server_labels"](root, index)
                    finally:
                        path.unlink()
            write_review(reviews, frame)
            # unfinished runs and malformed retained geometry cannot authorize human labels
            for bad_run in (dict(run, status="interrupted"), deepcopy(run)):
                # keep the same exact pair while making its dimensions ineligible
                if bad_run["status"] == "completed":
                    bad_run["images"][0]["dimensions"]["width"] = 0
                with self.assertRaises(ValueError):
                    REPORT["read_server_labels"](root, dict(index, runs=[bad_run]))
            self.assertEqual(len(REPORT["read_server_labels"](root, index)["records"]), 2)
            # reject a mismatched manifest size even if the retained image digest is unchanged
            changed_size = deepcopy(run)
            changed_size["images"][0]["source"]["size"] += 1
            with self.assertRaises(ValueError):
                REPORT["read_server_labels"](root, dict(index, runs=[changed_size]))
            # even same-length artifact replacement invalidates authoritative scoring
            (history / RUN / image["prepared"]["artifactId"]).write_bytes(b"replaced")
            with self.assertRaises(ValueError):
                REPORT["read_server_labels"](root, index)

    # calculate exact standard and long-context rates without double-counting cached tokens
    def test_cost_receipt(self):
        receipt = {"model": "gpt-6-luna", "service_tier": "default", "usage": {
            "input_tokens": 2779,
            "output_tokens": 3996,
            "total_tokens": 6775,
            "output_tokens_details": {"reasoning_tokens": 2624},
            "input_tokens_details": {"cached_tokens": 0, "cache_write_tokens": 2776,
                                     "cache_write_tokens_details": {"ttl_30m_tokens": 2776, "ttl_12h_tokens": 0}},
        }}
        self.assertEqual(REPORT["cost_nano_usd"](receipt), 2345300)
        receipt["usage"]["input_tokens_details"]["cached_tokens"] = 10
        with self.assertRaises(ValueError):
            REPORT["cost_nano_usd"](receipt)

    # blind sampling collapses only exact pairs even when prepared bytes are reused
    def test_sample_excludes_stale_runs_and_exact_aliases_only(self):
        with tempfile.TemporaryDirectory() as folder:
            history = Path(folder)
            run, image = make_frame(history)
            alias, _ = make_frame(history, "4" * 32)
            distinct, different_image = make_frame(history, "5" * 32, source_bytes=b"different source")
            stale, _ = make_frame(history, "6" * 32, source_bytes=b"unfinished source")
            stale["status"] = "cancelled"
            frames = REPORT["collect_frames"]({"runs": [run, alias, distinct, stale]})
            self.assertEqual(len(frames), 2)
            sample = REPORT["sample_frames"](frames, 80)
            self.assertEqual({frame["runId"] for frame in sample}, {RUN, distinct["runId"]})
            self.assertEqual({frame["preparedSha256"] for frame in sample}, {image["prepared"]["sha256"]})
            self.assertEqual({frame["sourceSha256"] for frame in sample},
                             {image["source"]["sha256"], different_image["source"]["sha256"]})
            self.assertEqual(REPORT["sample_frames"](dict(reversed(list(frames.items()))), 80), sample)
            self.assertIn("review=trial", sample[0]["url"])
            self.assertNotIn("occupancy", json.dumps(sample).lower())

    # independent labels are checked against exact artifacts and original model results
    def test_human_label_scoring(self):
        with tempfile.TemporaryDirectory() as folder:
            history = Path(folder)
            run, image = make_frame(history)
            index = {"generation": "generation-one", "runs": [run]}
            label = {
                "generation": index["generation"], "runId": RUN, "cameraId": CAMERA, "laneId": LANE,
                "sourceSha256": image["source"]["sha256"], "preparedSha256": image["prepared"]["sha256"],
                "humanOccupancy": "empty", "modelOccupancy": "empty",
            }
            envelope = {"schema": "ferry-fyi.camera-detection.trial-human-validation", "schemaVersion": 1,
                        "records": [label, dict(label), dict(label, generation="other")]}
            result = REPORT["score_labels"](history, index, envelope)
            self.assertEqual(result["scored"], 1)
            self.assertEqual(result["falsePositive"], 1)
            self.assertEqual(result["occupancyMismatch"], 1)
            # artifact integrity must be checked before scoring retained data
            (history / RUN / image["prepared"]["artifactId"]).write_bytes(b"changed")
            with self.assertRaises(ValueError):
                REPORT["score_labels"](history, index, envelope)

    # read the durable journal schema and report checked camera coverage without changing it
    def test_report_uses_durable_trial_journal(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            history = root / "history"
            history.mkdir(mode=0o700)
            run, _ = make_frame(history)
            run["attempts"] = []
            start = 1_796_583_200_000
            manifest = {"startAtMs": start, "endAtMs": start + 86_400_000, "model": "gpt-6-luna",
                        "cameraIds": [CAMERA], "budgetNanoUsd": 1_000_000_000, "historyLimitBytes": 503_316_480}
            journal = {"status": "active", "updatedAtMs": start + 1000, "haltReason": None,
                       "spentNanoUsd": 1000, "reservedNanoUsd": 0,
                       "ticks": [{"outcome": "completed", "selectedCameraIds": [CAMERA]}]}
            (root / "trial-manifest.json").write_text(json.dumps(manifest))
            (root / "trial-journal.json").write_text(json.dumps(journal))
            (history / "index.json").write_text(json.dumps({"generation": "generation-one", "runs": [run]}))
            output = subprocess.check_output([sys.executable, str(REPORT["__file__"]), folder, "--sample-size", "1"])
            result = json.loads(output)
            self.assertEqual(result["checkedCamerasById"], {CAMERA: 1})
            self.assertEqual(result["scheduledSlots"], 288)
            self.assertEqual(result["settledBudgetUsd"], 0.000001)
            self.assertEqual(result["blindSample"][0]["runId"], RUN)


if __name__ == "__main__":
    unittest.main()
