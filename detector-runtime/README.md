# Detector runtime

CPU-only Python HTTP service for image object detection. It keeps raw images in memory only and returns normalized detection boxes.

## API

- `GET /health` returns `{ "status": "ok", "provider": "..." }` without loading the model.
- `GET /ready` loads the configured model and returns `{ "status": "ready", "provider": "..." }`.
- `POST /detect` accepts image bytes as the request body and returns:

```json
{
  "detections": [
    {
      "label": "car",
      "confidence": 0.92,
      "box": { "x": 0.1, "y": 0.2, "width": 0.3, "height": 0.4 }
    }
  ]
}
```

Pass `X-Detection-Areas` as JSON with `allowedAreas` and `excludedAreas` polygon collections to crop detection to the bounding box of countable pixels and black out exclusions. Returned boxes remain normalized to the original image.

### Camera image preprocessing

`POST /prepare` prepares a camera frame for the private OpenAI line-estimation pipeline without loading or calling YOLO. Send the raw image bytes with:

- `X-Camera-Id`: the camera identifier.
- `X-Detection-Areas`: JSON containing at least one `allowedAreas` entry. Each allowed entry requires a unique `id`, a non-empty `label`, and a normalized polygon. `excludedAreas` entries require a polygon and may include an ID/label.
- Optional `frameSize: { "width": ..., "height": ... }` inside `X-Detection-Areas`. When supplied, it must exactly match the decoded source dimensions; mismatches return HTTP 400 instead of applying stale geometry.

The endpoint masks all non-target and excluded pixels and finds eight-connected regions in the effective mask. Disconnected regions are individually cropped and rotated at native scale, then deterministically rectangle-packed with optional lossless quarter turns and two-pixel gutters. Touching/overlapping lanes remain together; exclusion-separated fragments retain their original lane IDs. A bounded shelf search reduces canvas area without claiming globally optimal packing. The packed result is used only when its final annotated pixel area is smaller than the original common crop; connected regions, non-improving layouts, and fragmentation beyond the optimization budget retain the common crop.

Unique-color lane-section outlines, a compact non-target numeric legend, and PNG metadata preserve identity after rearrangement. A one-pixel perimeter exposes edge outlines without covering countable pixels. When another lane hides a shared or nested boundary inside the combined target mask, the processor colors only the one-pixel native boundary; coincident boundaries alternate their configured colors so one lane cannot overwrite another. It never fills or shades lane interiors. Interior sections also include explicit native pixel bounds in the legend. Annotation gutters may add pixels beyond the component crops without scaling. Non-right-angle rotations interpolate at native scale; quarter turns are lossless. The endpoint does not stretch, perspective-warp, downsample, archive, or infer over the image. The response is:

```json
{
  "imageBase64": "<base64 PNG without a data-URL prefix>",
  "fingerprint": "<canonical SHA-256>",
  "width": 128,
  "height": 64,
  "sourceWidth": 335,
  "sourceHeight": 249,
  "rotationDegrees": -12.5,
  "laneIds": ["lane-section-id"],
  "sections": [{
    "sourceBounds": [10, 20, 130, 65],
    "packedBounds": [1, 1, 121, 46],
    "rotationDegrees": -12.5,
    "laneIds": ["lane-section-id"]
  }]
}
```

Bounds use native pixel coordinates with exclusive right/bottom edges. `sections` is source-ordered regardless of packing order and maps original source rectangles to final PNG rectangles, including the annotation perimeter offset. A lane may appear in several sections but remains a single classification identity. Top-level `rotationDegrees` is zero for a composite with independently rotated sections; use each section's rotation instead. Legacy processors without `sections` remain readable by the server.

The versioned fingerprint covers decoded RGB pixels only where the canonical include/exclude mask is countable, along with source dimensions, lane IDs, and normalized area geometry. Its preprocessing-version salt invalidates classifications made from older packing or outline annotations. Labels, annotations, encoded-file differences, and pixels outside the target mask do not affect it. The PNG stores `cameraId`, `laneAnnotations`, `rotationDegrees`, `layoutVersion`, and `sections` text metadata; `laneAnnotations` maps compact visual markers and outline colors back to the returned lane IDs. Packed positions, black gutters, and colored boundary pixels do not represent real lane spacing, occupancy, or passing evidence.

### Archived trial review

The private development processor exposes `POST /prepare-review` only with
`ENABLE_CAMERA_PREPARE_REVIEW=1`. The owner-gated review server supplies the
retained source bytes and frozen geometry via the same two headers as
`/prepare`, plus the exact retained PNG digest in `X-Prepared-Sha256`.
Replay must regenerate that PNG byte-for-byte; a digest mismatch returns 409
and does not return a replacement image. Neither the original evidence nor
ordinary `/prepare` is changed, and no model is called.

A matching replay returns source and prepared digests, the clean display PNG's
`imageBase64`, `width` and `height`, and ordered
`laneContours: [{ "laneId": "...", "contours": [[[x, y], ...], ...] }]`.
The raster uses the exact masked and packed road pixels before outline ink,
with the archived legend unchanged. Each implicit closed contour follows the
complete lane mask in prepared pixel-boundary coordinates, including holes and
separate islands. Simplification stays within one native pixel of the mask
boundary and does not change the pixels or the archived lane IDs. The endpoint
admits at most two concurrent replays, with bounded source mask work, contour
output, and PNG size.

## Runtime

Default provider is `ultralytics-yolo` with the checksum-verified baked `/app/models/yolov8n.pt` weights on CPU. Swap implementations with `DETECTOR_PROVIDER`; use `noop` for health/smoke-only startup without model loading.

Environment:

- `DETECTOR_PROVIDER=ultralytics-yolo|noop`
- `DETECTOR_MODEL=/app/models/yolov8n.pt`
- `DETECTOR_CONFIDENCE=0.25`
- `ENABLE_CAMERA_PREPARE_REVIEW=1` (private development trial only; off by default)
- `PORT=8000`

## Local checks

```sh
cd detector-runtime
PYTHONPATH=. pytest -q
DETECTOR_PROVIDER=noop PORT=8000 uvicorn app.main:app --host 127.0.0.1 --port 8000
```

## Docker

```sh
docker build -t ferry-fyi-detector -f detector-runtime/Dockerfile detector-runtime
docker run --rm -p 8000:8000 ferry-fyi-detector
```
