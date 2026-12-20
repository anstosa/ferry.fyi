#!/usr/bin/env python3
"""Summarize retained trial evidence and generate blind human-review links."""

import argparse
import collections
import datetime
import hashlib
import json
import os
import re
import stat
from pathlib import Path
from urllib.parse import urlencode
from zoneinfo import ZoneInfo

PACIFIC = ZoneInfo("America/Los_Angeles")
ORIGIN = "https://dev.ferry.fyi"
REVIEW_LIMIT = 16 * 1024
FRAME_LIMIT = 1024
MAX_ARTIFACT_SIZE = 42 * 1024 * 1024
ID = re.compile(r"[0-9a-f]{32}")
HASH = re.compile(r"[0-9a-f]{64}")
CAMERA_ID = re.compile(r"[0-9]{1,16}")
REVIEWED_AT = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{3}Z")
PAIR_KEYS = ("generation", "cameraId", "sourceSha256", "preparedSha256")
REVIEW_KEYS = {*PAIR_KEYS, "runId", "runStartedAt", "reviewedAt", "labels"}
OCCUPANCIES = ("empty", "low", "high", "full", "unreadable")


# read only the requested trial's committed private evidence
def read_json(file):
    return json.loads(file.read_text(encoding="utf-8"))


# check opaque identifiers before constructing a private path
def matches(pattern, value):
    return isinstance(value, str) and pattern.fullmatch(value) is not None


# reject symlink directories and group-readable evidence roots
def require_private_directory(path):
    mode = path.lstat().st_mode
    # only the trial's private namespace can establish provenance
    if not stat.S_ISDIR(mode) or mode & 0o077:
        raise ValueError("invalid private evidence directory")


# enforce native private file admission without following links or waiting for a pipe
def private_bytes(path, limit):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as file:
        metadata = os.fstat(file.fileno())
        # cap allocation before reading any evidence
        if not stat.S_ISREG(metadata.st_mode) or metadata.st_mode & 0o077 or metadata.st_size > limit:
            raise ValueError("invalid private evidence file")
        data = file.read(metadata.st_size + 1)
        # do not accept bytes from a changing file
        if len(data) != metadata.st_size:
            raise ValueError("private evidence size changed")
        return data


# recognize only frozen geometry that could accept a complete server review
def reviewable_lanes(run, image):
    # unfinished outcomes cannot establish independent ground truth
    if run.get("status") not in ("completed", "partial", "failed") or not image:
        return []
    # require both retained image roles and their exact digests
    for kind in ("source", "prepared"):
        descriptor = image.get(kind)
        # unknown or missing evidence never enters the sample pool
        if (not isinstance(descriptor, dict) or descriptor.get("kind") != kind
                or descriptor.get("contentType") not in ("image/png", "image/jpeg")
                or not matches(HASH, descriptor.get("sha256"))):
            return []
    dimensions = image.get("dimensions")
    # malformed geometry is never a reviewable pair
    if not isinstance(dimensions, dict):
        return []
    values = (dimensions.get(axis) for axis in ("width", "height", "sourceWidth", "sourceHeight"))
    lanes = dimensions.get("laneIds")
    # use the server's bounded positive dimensions and ordered unique lane identities
    if (any(type(value) not in (int, float) or not 0 < value < float("inf") for value in values)
            or not isinstance(lanes, list) or not 0 < len(lanes) <= 256
            or any(not isinstance(lane, str) or not 0 < len(lane) <= 256 for lane in lanes)
            or len(set(lanes)) != len(lanes)):
        return []
    return lanes


# validate one complete authoritative sidecar before exposing any of its labels
def validate_server_review(history, generation, runs, key, frame):
    # canonical identifiers and exact fields are required before lookup or hashing
    if (not isinstance(frame, dict) or frame.keys() != REVIEW_KEYS
            or not matches(ID, frame["generation"]) or frame["generation"] != generation
            or not matches(ID, frame["runId"]) or not matches(CAMERA_ID, frame["cameraId"])
            or not matches(HASH, frame["sourceSha256"]) or not matches(HASH, frame["preparedSha256"])):
        raise ValueError("invalid server-review identity")
    identity = tuple(frame[field] for field in PAIR_KEYS)
    digest = hashlib.sha256(json.dumps(identity, separators=(",", ":")).encode()).hexdigest()
    # a valid-looking digest is not interchangeable with another frame filename
    if digest != key:
        raise ValueError("server-review identity mismatch")
    run = runs.get(frame["runId"])
    # timestamps come from the committed run and server clock, not browser input
    if (not run or type(frame["runStartedAt"]) is not int or frame["runStartedAt"] != run["startedAt"]
            or not matches(REVIEWED_AT, frame["reviewedAt"])):
        raise ValueError("invalid server-review provenance")
    datetime.datetime.fromisoformat(frame["reviewedAt"].replace("Z", "+00:00"))
    images = [image for image in run["images"] if image["cameraId"] == frame["cameraId"]]
    image = images[0] if len(images) == 1 else None
    lanes = reviewable_lanes(run, image)
    labels = frame["labels"]
    # exact pairs must retain a full set of authoritative lane answers
    if (not lanes or frame["sourceSha256"] != image["source"]["sha256"]
            or frame["preparedSha256"] != image["prepared"]["sha256"]
            or not isinstance(labels, list) or len(labels) != len(lanes)):
        raise ValueError("invalid server-review frame")
    # original lane order enforces uniqueness and complete coverage in one pass
    for lane, label in zip(lanes, labels):
        # no extra predictions or unknown lane states can become human ground truth
        if (not isinstance(label, dict) or label.keys() != {"laneId", "humanOccupancy"}
                or label["laneId"] != lane or label["humanOccupancy"] not in OCCUPANCIES):
            raise ValueError("invalid server-review label")
    artifact(history, frame["runId"], image["source"])
    artifact(history, frame["runId"], image["prepared"])


# load server-persisted independent labels without changing the retained trial
def read_server_labels(root, index):
    directory = root / "human-reviews"
    try:
        require_private_directory(directory)
    except FileNotFoundError:
        # an unreviewed trial does not necessarily have a sidecar directory yet
        return None
    runs = {run["runId"]: run for run in index["runs"]}
    # the retained run alias must resolve unambiguously to one record
    if len(runs) != len(index["runs"]):
        raise ValueError("duplicate retained run identity")
    records = []
    count = 0
    # bound both interrupted temporaries and committed sidecars
    for entries, path in enumerate(directory.iterdir(), start=1):
        # reject unexpected overflow before allocating more review records
        if entries > FRAME_LIMIT * 2:
            raise ValueError("invalid server-review directory size")
        # interrupted unpublished bytes are not human ground truth
        if re.fullmatch(r"\.pending-[0-9a-f]{32}", path.name):
            continue
        count += 1
        # only an exact digest filename is a committed sidecar
        if count > FRAME_LIMIT or not re.fullmatch(r"[0-9a-f]{64}\.json", path.name):
            raise ValueError("invalid server-review file")
        frame = json.loads(private_bytes(path, REVIEW_LIMIT))
        validate_server_review(root / "history", index["generation"], runs, path.stem, frame)
        provenance = {field: frame[field] for field in (*PAIR_KEYS, "runId")}
        records.extend({**provenance, **label} for label in frame["labels"])
    return {"schema": "ferry-fyi.camera-detection.trial-human-validation", "schemaVersion": 1, "records": records}


# calculate standard luna charges from exact numeric receipt fields
def cost_nano_usd(receipt):
    usage = receipt["usage"]
    details = usage["input_tokens_details"]
    writes = details["cache_write_tokens_details"]
    i = usage["input_tokens"]
    o = usage["output_tokens"]
    c = details["cached_tokens"]
    w = details["cache_write_tokens"]
    w30 = writes["ttl_30m_tokens"]
    w12 = writes["ttl_12h_tokens"]
    reasoning = usage["output_tokens_details"]["reasoning_tokens"]
    # reject unknown or inconsistent usage rather than reporting it as free
    if (
        receipt.get("model") != "gpt-6-luna"
        or receipt.get("service_tier") != "default"
        or any(type(v) is not int or v < 0 for v in (i, o, c, w, w30, w12, reasoning, usage["total_tokens"]))
        or i > 1_050_000
        or o > 4_000
        or reasoning > o
        or c + w > i
        or w30 + w12 != w
        or usage["total_tokens"] != i + o
    ):
        raise ValueError("unpriced receipt")
    input_cost = (i - c - w) * 100 + c * 10 + w30 * 125 + w12 * 250
    # apply the documented long-context multipliers
    if i > 272_000:
        return input_cost * 2 + o * 750
    return input_cost + o * 500


# verify one manifest-listed artifact without exposing its bytes in reports
def artifact(history, run_id, descriptor):
    # refuse path components outside the private identifier grammar
    if not matches(ID, run_id) or not matches(ID, descriptor.get("artifactId")):
        raise ValueError("invalid artifact identity")
    size = descriptor.get("size")
    # never read an unbounded or malformed evidence descriptor
    if type(size) is not int or not 0 < size <= MAX_ARTIFACT_SIZE or not matches(HASH, descriptor.get("sha256")):
        raise ValueError("invalid artifact descriptor")
    directory = history / run_id
    require_private_directory(history)
    require_private_directory(directory)
    data = private_bytes(directory / descriptor["artifactId"], size)
    # refuse mismatched or missing evidence
    if len(data) != size or hashlib.sha256(data).hexdigest() != descriptor["sha256"]:
        raise ValueError("artifact integrity mismatch")
    return data


# establish that a retained observation was actually checked in this run
def current_observation(run, image):
    # prefer actual submitted or fingerprint-reused evidence
    if run["status"] not in ("completed", "partial") or image["disposition"] not in ("submitted", "reused"):
        return None
    state = json.loads(run["stateJson"] or "{}")
    observation = state.get("cameras", {}).get(image["cameraId"])
    # do not score stale, failed, or unavailable state as a current classification
    if (
        not observation
        or run.get("error")
        or observation.get("error")
        or image.get("error")
        or (observation.get("checkedAt") or 0) < run["startedAt"]
        or not observation.get("result")
    ):
        return None
    return observation


# collect unique image identities and immutable manifest references
def collect_frames(index):
    frames = {}
    # retain the earliest reviewable occurrence of each exact pair in this generation
    for run in sorted(index["runs"], key=lambda run: (run["startedAt"], run["runId"])):
        # geometry and manifest roles determine which retained pairs can be reviewed
        for image in run["images"]:
            # retain failures with exact evidence for coverage measurement
            if not reviewable_lanes(run, image):
                continue
            key = (image["cameraId"], image["source"]["sha256"], image["prepared"]["sha256"])
            frames.setdefault(key, (run, image))
    return frames


# choose a deterministic camera/time-stratified sample without model labels
def sample_frames(frames, size):
    strata = collections.defaultdict(list)
    # stratify by camera and four-hour local capture window
    for key, (run, image) in frames.items():
        hour = datetime.datetime.fromtimestamp(run["startedAt"] / 1000, PACIFIC).hour
        strata[(image["cameraId"], hour // 4)].append((key, run, image))
    # hashing both digests orders exact pairs without using model predictions
    for rows in strata.values():
        rows.sort(key=lambda row: hashlib.sha256(":".join(row[0]).encode()).hexdigest())
    queues = [collections.deque(strata[key]) for key in sorted(strata)]
    selected = []
    # cycle evenly through available strata until the requested sample is filled
    while len(selected) < size and queues:
        remaining = []
        for queue in queues:
            # consume at most one frame per stratum each pass
            if len(selected) < size and queue:
                _, run, image = queue.popleft()
                query = urlencode({"review": "trial", "runId": run["runId"], "cameraId": image["cameraId"]})
                selected.append({
                    "runId": run["runId"],
                    "cameraId": image["cameraId"],
                    "localTime": datetime.datetime.fromtimestamp(run["startedAt"] / 1000, PACIFIC).isoformat(),
                    "sourceSha256": image["source"]["sha256"],
                    "preparedSha256": image["prepared"]["sha256"],
                    "url": f"{ORIGIN}/dev/camera-detection/ai?{query}",
                })
            # retain nonempty strata for the next pass
            if queue:
                remaining.append(queue)
        queues = remaining
    return selected


# score exported human labels against committed model state, not exported predictions
def score_labels(history, index, labels):
    # reject unrelated export envelopes
    if labels.get("schema") != "ferry-fyi.camera-detection.trial-human-validation" or labels.get("schemaVersion") != 1:
        raise ValueError("unsupported human-label export")
    runs = {run["runId"]: run for run in index["runs"]}
    counts = collections.Counter()
    seen = set()
    # score each independent human lane label once
    for label in labels["records"]:
        identity = (label["cameraId"], label["sourceSha256"], label["preparedSha256"], label["laneId"])
        # make duplicate exports unable to inflate sample size
        if identity in seen:
            continue
        run = runs.get(label["runId"])
        # do not compare labels from another history generation
        if not run or label["generation"] != index["generation"]:
            counts["unmatched"] += 1
            continue
        image = next((item for item in run["images"] if item["cameraId"] == label["cameraId"]), None)
        # bind to both immutable image artifacts before accepting a label
        if (
            not image
            or (image.get("source") or {}).get("sha256") != label["sourceSha256"]
            or (image.get("prepared") or {}).get("sha256") != label["preparedSha256"]
            or label["laneId"] not in (image.get("dimensions") or {}).get("laneIds", [])
        ):
            counts["unmatched"] += 1
            continue
        seen.add(identity)
        artifact(history, run["runId"], image["source"])
        artifact(history, run["runId"], image["prepared"])
        human = label["humanOccupancy"]
        observation = current_observation(run, image)
        lanes = observation["result"]["lanes"] if observation else []
        predicted = next((lane for lane in lanes if lane["laneId"] == label["laneId"]), None)
        model = predicted.get("occupancyState") if predicted else None
        # visibility uncertainty is not an empty-lane label
        if human == "unreadable":
            counts["humanUnreadable"] += 1
            counts["unavailableOnUnreadable" if predicted is None else "modelAbstainedOnUnreadable" if model is None else "modelClassifiedUnreadable"] += 1
            continue
        # admit only the documented occupancy categories
        if human not in ("empty", "low", "high", "full"):
            counts["invalidHumanLabel"] += 1
            continue
        counts["humanReadable"] += 1
        # track absent current results separately from an explicit model abstention
        if predicted is None:
            counts["unavailableOnReadable"] += 1
            continue
        # count model abstentions separately from presence/absence disagreements
        if model is None:
            counts["modelAbstainedOnReadable"] += 1
            continue
        counts["scored"] += 1
        counts["exactOccupancy" if model == human else "occupancyMismatch"] += 1
        truth = human != "empty"
        prediction = model != "empty"
        counts["truePositive" if truth and prediction else "trueNegative" if not truth and not prediction else "falsePositive" if prediction else "falseNegative"] += 1
    # report denominators explicitly rather than silently dropping unscored labels
    return dict(counts)


# provide progress, cost evidence, and optional blind review and scoring output
def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trial_dir", type=Path)
    parser.add_argument("--sample-size", type=int, default=0)
    parser.add_argument("--labels", type=Path)
    args = parser.parse_args()
    # keep sample output bounded to the approved human-review scale
    if not 0 <= args.sample_size <= 100:
        parser.error("sample-size must be between 0 and 100")
    root = args.trial_dir.expanduser().resolve(strict=True)
    history = root / "history"
    manifest = read_json(root / "trial-manifest.json")
    journal = read_json(root / "trial-journal.json")
    index = read_json(history / "index.json")
    disposition = collections.Counter()
    outcomes = collections.Counter()
    cost = 0
    unpriced = 0
    # include every retained attempt that may have incurred a charge
    for run in index["runs"]:
        outcomes.update([run["status"]])
        disposition.update(image["disposition"] for image in run["images"])
        for attempt in run["attempts"]:
            # missing usage cannot be included in the known-cost total
            try:
                if not 200 <= attempt["httpStatus"] < 300:
                    raise ValueError("unpriced provider outcome")
                receipt = json.loads(artifact(history, run["runId"], attempt["response"]))
                cost += cost_nano_usd(receipt)
            except (KeyError, TypeError, ValueError, OSError):
                unpriced += 1
    frames = collect_frames(index)
    # summarize the immutable time window and the independently durable admission ledger
    slot_outcomes = collections.Counter(tick.get("outcome") or "unfinished" for tick in journal["ticks"])
    local_time = lambda milliseconds: datetime.datetime.fromtimestamp(milliseconds / 1000, PACIFIC).isoformat()
    report = {
        "trial": str(root),
        "status": journal["status"],
        "startLocal": local_time(manifest["startAtMs"]),
        "endLocal": local_time(manifest["endAtMs"]),
        "lastJournalUpdateLocal": local_time(journal["updatedAtMs"]),
        "haltReason": journal["haltReason"],
        "model": manifest["model"],
        "cameraIds": manifest["cameraIds"],
        "observedSlots": len(journal["ticks"]),
        "scheduledSlots": (manifest["endAtMs"] - manifest["startAtMs"]) // 300_000,
        "slotOutcomes": dict(slot_outcomes),
        "checkedCamerasById": dict(collections.Counter(camera for tick in journal["ticks"] for camera in tick["selectedCameraIds"])),
        "settledBudgetUsd": journal["spentNanoUsd"] / 1_000_000_000,
        "outstandingReservationUsd": journal["reservedNanoUsd"] / 1_000_000_000,
        "maximumBudgetUsd": manifest["budgetNanoUsd"] / 1_000_000_000,
        "historyLimitBytes": manifest["historyLimitBytes"],
        "historyGeneration": index["generation"],
        "runs": len(index["runs"]),
        "runOutcomes": dict(outcomes),
        "imageDispositions": dict(disposition),
        "uniqueReviewableFrames": len(frames),
        "knownTokenPricedUsd": cost / 1_000_000_000,
        "unpricedAttempts": unpriced,
    }
    # include only the bounded requested sample, without model answers
    if args.sample_size:
        report["blindSample"] = sample_frames(frames, args.sample_size)
    # prefer an explicit export while otherwise scoring the authoritative server records
    labels = read_json(args.labels) if args.labels else read_server_labels(root, index)
    # emit scores only after the entire selected input has been validated
    if labels is not None:
        report["humanValidation"] = score_labels(history, index, labels)
        report["humanValidationSource"] = "export" if args.labels else "server"
    print(json.dumps(report, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
