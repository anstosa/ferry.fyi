# Internal OpenAI camera pipeline

This opt-in server pipeline is separate from the existing YOLO detector and
public camera results. It is for owner-only inspection and subsequent model
benchmarks. No model is selected by default, and no public endpoint invokes it.

## Configuration

Apply the `20261023000100-create-openai-camera-pipeline-state.js` migration
through the normal database migration command before enabling the pipeline.
Build the updated detector runtime so that its non-inference `/prepare`
endpoint is available. This endpoint reuses Pillow but never runs YOLO.

The following server-only environment variables are required:

| Variable                              | Meaning                                                                                                         |
| ------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| `OPENAI_CAMERA_ENABLED`               | Must be exactly `true` for automatic scheduling; defaults disabled. Manual owner diagnostics do not require it. |
| `OPENAI_CAMERA_API_KEY`               | Dedicated camera key; never falls back to `OPENAI_API_KEY`.                                                     |
| `OPENAI_CAMERA_MODEL`                 | Explicit model/candidate chosen for later benchmarking; no default.                                             |
| `OPENAI_CAMERA_PREPROCESSOR_ENDPOINT` | Private `/prepare` URL, e.g. `http://detector:8000/prepare` in Compose.                                         |
| `OPENAI_CAMERA_IMAGE_DETAIL`          | `auto` by default; `low`, `high`, and `original` depend on model support.                                       |

Provision keys outside Git. Changing configuration does not enable public
rollout. Model-selection benchmarks, live activation, and production deployment
remain separate operator actions. Do not enable a candidate in production just
to test configuration readiness.

## Owner access

`GET /api/admin/openai-cameras` returns readiness (never the API key), the
versioned prompt, reviewed camera/lane metadata, storage availability, and the
latest durable state. It requires the existing verified owner bearer token and
uses `Cache-Control: no-store`. A GET only reads stored evidence; it never
fetches a camera or calls OpenAI. Before migration the endpoint reports
`storageAvailable: false` without exposing database details.

The existing `/admin?tab=operations` screen lists
`openai-camera-line-detection-refresh`. The normal owner-operation confirmation
and lease apply. Manual invocation outside the first 30 seconds of a five-minute
boundary does not create an off-tick prompt, and invoking while disabled spends
nothing. The singleton scheduler starts rounds at `:00`, `:05`, `:10`, etc.; it
does not warm this pipeline with an off-tick startup inference.

## Sampling and search

- Production and diagnostic runs require each camera's `reviewed` flag to be
  exactly `true`. Unreviewed cameras are excluded before image preparation,
  classification reuse, and queue-tail searches; old history remains available
  but cannot reactivate them. Editor crop previews remain available for review.
- Each camera can be submitted at most once per clock slot, not once per rolling
  300 seconds. A 10:01 follow-up is eligible again at 10:05, but not at 10:04.
- One initial prompt groups the selected changed images across terminals.
  Follow-ups are serial and contain one additional camera. Empty selections
  send no prompt. An expired round does not submit into a newer slot or accept
  late model results as current evidence.
- Cold start and periodic validation scan the entire enabled/reviewed annotated
  set. Full validation is capped at 15-minute intervals; stable checks back off
  from 5 to 10 to 15 minutes. Changed or uncertain evidence resets the backoff.
- Ordinary checks run only when a non-cancelled vehicle departure is predicted
  within the next hour or occurred in the previous fifteen minutes. No-service
  and overnight schedules do not trigger image or model work.
- Full scans also run on the last tick strictly before the app's current
  delay-adjusted predicted departure. Predicted 10:03 scans at 10:00; predicted
  10:10 scans at 10:05. Later delay predictions can require a later scan.
  Cancelled and passenger-only sailings do not trigger a vehicle-queue scan.
- Otherwise start at the previous furthest non-empty, non-passing camera and
  move outward or inward to bound the new tail. Visibility/fetch failures are
  unknown, never evidence that the queue is empty. Paired views retain their
  common physical-marker identity.

## Image preparation and results

The processor validates the annotated source dimensions and masks target/excluded
polygons. It individually crops and rotates disconnected effective regions at
native scale, then rectangle-packs them with optional lossless quarter turns and
two-pixel gutters. Touching/overlapping lanes stay together; exclusions can split
one lane across several packed regions without duplicating its classification.
A deterministic bounded search selects a packed layout only if the final
annotated image has less pixel area than the common rotated crop. Connected
masks, non-improving layouts, and excessive fragmentation retain the common crop.
It never downsamples. Unique-color outlines and a compact non-target numeric legend identify
every ordered section. Outer outlines stay outside the target mask where possible.
Shared or nested boundaries hidden by another lane use only one pixel of native
boundary ink, and coincident outlines alternate colors rather than hiding an
earlier lane. Lane interiors are never filled or shaded. A one-pixel black
perimeter keeps outer edges visible; interior sections also include native pixel
bounds in the legend. The annotation gutter may
increase dimensions beyond the minimum-area lane crop, but never rescales it. Non-right-angle rotation
uses interpolation, not scaling.

Preview and history expose each region's original source bounds, packed output
bounds, lane IDs, and independent rotation. Top-level rotation is zero for a
packed composite, not a claim that every section is unrotated. The prompt tells
the model that artificial gutters are not vehicle gaps, empty lane length, or
passing evidence. Colored boundary ink is likewise not occupancy or passing
evidence. The preprocessing and prompt versions invalidate old cached classifications.

Canonical decoded countable-pixel fingerprints ignore outside-lane changes,
annotation ink, and image metadata. Unchanged lane content can reuse the prior
classification even in a mandatory full scan. Model, prompt, and geometry
changes invalidate relevant cached results. Source freshness and check time
remain distinct from inference time; stale/frozen source evidence is not
reported as a fresh empty lane.

The strict model response contains only camera ID, image visibility flag, and
per-section camera/lane IDs, skip flag, `empty | low | high | full` occupancy,
and passing flag. Visibility-skipped sections keep their IDs and have null
occupancy/passing. Passing from a still is a gap-based heuristic, not measured
motion. Invalid, incomplete, refused, or failed responses are not converted
into empty results or retried inline. Responses are sent with `store: false`.

Clinton front/back sections are explicitly mapped to physical lanes, including
the irregular Lane 6 Back ID. Server-side occupancy averages equally using
coarse scores `empty=0`, `low=0.25`, `high=0.675`, `full=1`, then thresholds
0/50%/85%; full + empty becomes high. These scores are not measured percentages.
An invisible required section makes combined occupancy unknown; raw section
passing evidence remains separate.

Only derived results, fingerprints, timings, and attempt reservations are
persisted in the singleton `OpenaiCameraPipelineStates` JSONB row. A monotonic
round claim and fenced saves prevent replay across restarts and stale owners.
Raw frames and the dedicated key are not stored there. A timed-out request can
still have incurred provider cost; reservations prevent automatic replay, not
an unsupported exactly-once billing guarantee.

## Development-only diagnostics

The Detector's **AI** tab at `/dev/camera-detection/ai` can explicitly start one
immediate, isolated iteration. It uses the same queue-search, image freshness,
unchanged-frame reuse, strict provider validation, and lane aggregation code as
the scheduled pipeline. Only clock-slot, service-window, and adaptive-backoff
eligibility are bypassed. Its real-time deadline is four minutes thirty seconds.
It never writes the scheduled JSONB state or acquires a scheduled-operation lease.

The **Detect** action above an editor or benchmark image starts that same
OpenAI workflow for **only the displayed camera**. It no longer requests YOLO
bounding boxes. The request is `POST /api/admin/camera-detection/ai/runs` with
exactly `{ "cameraId": "9048" }`, for example. The server selects the saved,
enabled, reviewed camera definition and rejects invalid or unavailable targets
before preparing images, creating history, or submitting a provider request.
No other camera is fetched or submitted by this scoped iteration. An empty
object retains the AI tab's existing full diagnostic iteration.

Detect acquires the latest canonical live source for that camera, including
when the browser is displaying an older benchmark frame. It uses **saved**
geometry, never unsaved browser polygons or a caller-supplied image URL. The
retained source and prepared artifacts identify the actual classified image.
The scoped run retains the full saved-inventory inference key so preparation,
prompt/schema validation, unchanged-image reuse, and physical-lane aggregation
remain the same as production. Results are lane occupancy, passing heuristics,
visibility, reuse, and failures rather than vehicle bounding boxes.

Each explicit Detect click starts at most one tracked run. Read-only polling
observes it without starting further inference; authorization recovery, a
network failure, or navigation never automatically replays the paid-capable
POST. Its evidence remains in the same private diagnostic history and does not
publish public camera results or enable automatic scheduling.

Owner-only, `no-store` routes under `/api/admin/camera-detection` provide
`POST /crop-preview`, `GET /ai`, `POST /ai/runs`, run/artifact GETs, and
`POST /ai/reset`. They are absent outside development. Crop preview accepts
only a saved camera ID and uses canonical saved polygons with the exact acquired
source image; it makes no inference call. The AI run returns 202 only after a
durable claim and shutdown-tracked task exist. Overlap returns 409. Missing
dedicated configuration returns 412, even if a generic OpenAI key exists.

History and reusable diagnostic state live in `.cache/camera-detection-ai`, not
the live pipeline row. Source/prepared images, exact serialized provider
requests (including prompt, schema, and ordered image mapping), sanitized
responses, attempt outcomes, and derived lane state remain until an explicit
typed **Reset history**. Images are authenticated blobs; model text is inert.
Never share this private directory or commit its contents.

The store requires a local POSIX filesystem, uses private directories/files
(0700/0600), and rejects ambiguous ownership. An exclusive acquisition gate
serializes owner recovery and release; only positively dead same-host owners
are recoverable. Immutable flushed artifacts/manifests become visible through
a committed index. Capacity is bounded at 2 GiB total and 512 MiB per run, with
4 MiB response and 256 KiB finalization reservations before dispatch. Existing
history is not evicted to make room. Full storage fails closed before spending.
Reset atomically changes generation before cleanup and fences late completions.
Recovery remnants are quarantined outside current history and are never served
or automatically deleted by a later history reset.

A crash or transport failure after dispatch can leave an `outcome_unknown`
attempt. It is retained for inspection, never automatically replayed. The key,
authorization headers, and unexpected exception causes are not retained.
Sanitized response evidence preserves only documented nonnegative safe-integer
usage counters: input, output, total, cached input, cache writes (including
30-minute/12-hour breakdowns), and reasoning output. Model and served tier are
retained for token-priced cost estimates. Credential-shaped fields elsewhere,
unknown usage fields, and nonnumeric counter values remain removed or redacted.
Reasoning is already included in output usage; cached/write tokens are portions
of input usage, not additional tokens. Older immutable response artifacts that
redacted these counters cannot be used to reconstruct an exact token cost.
Shutdown cancels and drains diagnostic work before releasing storage ownership.
Real accuracy, billing, and model selection remain a separate benchmark phase.

## 24-hour development shadow trial

The bounded shadow trial uses the native runtime's scheduled OpenAI camera
round driver, not repeated manual diagnostic calls. It is deliberately separate
from the production scheduler and from the original manual diagnostic history.
Only the eight saved, reviewed Clinton/Mukilteo cameras and `gpt-6-luna` with
`auto` image detail are admitted. The existing terminal actor supplies the same
delay-adjusted vehicle departure projections as production. Service windows,
mandatory full scans, slot claims, adaptive backoff, queue-tail search and image
reuse all remain in effect. Each trial captures a fixed annotation snapshot;
changes to editable camera geometry do not change the running experiment.

An operator explicitly enables this local-only mode with
`FERRY_LOCAL_CAMERA_AI_TRIAL_DIR`, pointing to a private, dedicated trial
directory. It uses a fixed 24-hour interval, a durable per-slot and per-attempt
accounting journal, a $1 token-priced budget, and a bounded private history
store. Budget reservation precedes every provider dispatch; a missing usage
receipt or uncertain outcome retains the reservation and stops additional
paid work. The trial never changes the production camera JSONB state or
publishes public detection results. The original manual history remains
untouched in its existing directory. During the trial, manual starts and
history resets are unavailable; owner-only history and artifact reads remain
available. No trial should start automatically without explicit operator scope
and a reviewed storage/budget limit.

To stop this one trial early, create its private, empty `stop.requested`
marker (mode 0600) in the trial directory. The next admission check records
the stop and prevents another paid request; an already dispatched request may
finish and be accounted for. Keep the release and trial configuration installed
to continue reviewing its history after expiry. Do not remove or recreate the
journal to resume a halted trial.

Review the exact retained source/prepared pair and its frozen lane IDs in the
owner-only trial review workflow. Label visible road occupancy independently of
the model; use unreadable rather than empty for genuinely uncertain pixels.
Desktop displays Original above Prepared; mobile keeps the two image tabs.
Both views use antialiased, non-scaling one-CSS-pixel vector borders, including
Fit, 2× and 4× enlargement. Original borders and exclusion cuts come only from
the hash-verified trial annotation snapshot and matching source dimensions.
Prepared uses continuous closed contours from the full lane masks, not sampled
colored pixels. Its clean background is replayed from the exact retained source
and frozen geometry by the private processor. A replay is accepted only when
its canonical annotated PNG hashes identically to the stored Prepared artifact;
the original under-outline pixels and non-target legend are preserved. Bounded
one-native-pixel contour simplification removes raster stairs while retaining
holes and tiny disconnected regions. An unavailable or mismatched replay shows
an explicit unavailable notice rather than pixel tracing or black-filled ink.
These are display-only layers: downloadable
images, image hashes, human labels and model inputs remain unchanged. Missing
or mismatched frozen geometry never falls back to today's editable polygons.
Reveal the model result only after the server acknowledges the complete human
labels. Owner-only `GET /api/admin/camera-detection/ai/trial-reviews` reloads
saved labels and `POST` saves one exact retained frame. Requests include the
history generation, run/camera IDs, both image hashes and one human occupancy
per frozen lane ID; predictions and client timestamps are not accepted.
The first saved answer is immutable; identical retries return the original
record and different answers return `409` rather than overwriting another
browser's review. Optional exports remain keyed by immutable image identity,
so scoring never overwrites provider predictions or reuses a different live image. Report
representative-sample accuracy and deliberately selected difficult-case
accuracy separately. Motion cannot be established from one still frame;
passing remains a spacing heuristic.

After a frame's labels are saved, Enter and **Review next frame** share the same
navigation action: uniformly sample an untagged, reviewable frame across the
entire retained archive, including newer and older batches and earlier cameras.
The existing owner-only saved-review read returns the full bounded inventory of
unreviewed exact pairs, deduplicated by generation, camera ID, source digest and
prepared digest. Repeated run aliases receive only one sampling ticket. The client
refreshes that inventory before each uniform draw and loads details only for the
selected run; manual history pagination remains independent. Saved labels are refreshed before each draw, and navigation stops when
no untagged frames remain. Native focused controls keep Enter, while blind or
failed forms require an explicit save/retry
button rather than implicit Enter submission.

Saved labels live in private `human-reviews/<sha256>.json` sidecars beside the
completed trial, not inside the inference history. Each file is at most 16 KiB,
with at most 1,024 admissible exact frame identities (16 MiB maximum metadata).
The trial writer reserves this metadata allowance before admitting history and
halts before retaining more unique pairs than the review namespace can hold.
The full review allowance must fit within the existing history capacity; it
does not increase the approved trial limit. Both native and Node development
readers use the same create-only, synced publication format. Evidence and model
results remain unchanged. Unpublished `.pending-<32-hex>` files are ignored;
normal requests remove their own temporary files, never another writer's.

For the Docker development stack, explicitly mount an already completed trial
using the optional overlay. Set `FERRY_LOCAL_CAMERA_AI_TRIAL_HOST_DIR` to its
existing absolute host path and create its empty `human-reviews` directory
with mode `0700` as the trial owner. Then run:

```sh
scripts/dev-compose.sh -p ferryfyi -f docker-compose.camera-trial-review.yml \
  up -d --no-deps --wait detector server
```

The wrapper preserves the existing `.envrc` application configuration. Use the
overlay for subsequent `up`/recreate operations; ordinary
`restart` preserves the installed mounts. The overlay mounts the original
trial read-only and only `human-reviews` read-write. It does not start a
scheduler, detector or paid request. The Node compatibility reader accepts only
expired completed native trials with settled accounting; it never opens or
rewrites the native inference store. Without explicit trial configuration,
trial-review APIs fail closed instead of selecting unrelated manual history.

The overlay also mounts the detector's checked-in kernel source read-only and
explicitly enables private `POST /prepare-review` with
`ENABLE_CAMERA_PREPARE_REVIEW=1`. That endpoint is absent by default and never
invokes the detection/inference provider. The owner gateway sends only verified
archive bytes to a pinned private processor address, with no redirects, a
15-second run deadline, two concurrent replay slots, bounded PNG/contour replies,
and a memory-only 16-entry/8 MiB cache. No new images, datasets or replay files
are retained. The ordinary `/prepare` bytes and pipeline fingerprint are unchanged.

Run the read-only report against the approved trial directory to summarize
retained attempts and generate up to 100 camera/time-stratified blind-review
links. Export the completed labels from the review UI and pass the export
file to score it against verified retained image and lane evidence:

```sh
python3 scripts/report-camera-shadow-trial.py "$FERRY_LOCAL_CAMERA_AI_TRIAL_DIR" --sample-size 80
python3 scripts/report-camera-shadow-trial.py "$FERRY_LOCAL_CAMERA_AI_TRIAL_DIR" --labels human-labels.json
```

Without `--labels`, the report automatically scores server-saved sidecars when
present. `--labels` selects an explicit exported file instead.

The token-priced total is an estimate from actual returned usage; unpriced
attempts are counted explicitly, never silently treated as zero. The durable
trial accounting remains the authoritative budget fence.

## Validation without paid calls

```sh
yarn test tests/server/openai-camera-*.test.ts
# run durable fencing against a disposable local postgres database
OPENAI_CAMERA_STORE_TEST_DATABASE_URL="$DATABASE_URL" yarn test tests/server/openai-camera-store-postgres.test.ts
yarn type-check:server
yarn lint:js:server
cd detector-runtime && PYTHONPATH=. python -m pytest -q
```

The opt-in PostgreSQL suite creates and removes its own isolated schema and is
enabled in CI. Point it only at a disposable test database, not production.

Tests mock OpenAI and camera transport, and exercise synthetic pixel geometry,
strict outputs, all front/back combinations, queue search, delayed departures,
slot eligibility, stable backoff, stale imagery, and persistent round fencing.
Accuracy, real token usage, and model selection require the separate planned
benchmark phase.
