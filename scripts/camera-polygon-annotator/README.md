# Ferry FYI camera detection debugger

Recommended launch from the repo root:

```bash
yarn container:up
yarn start
```

Open the main menu as the owner in development and select **Detector**:

```text
http://localhost:4040/dev/camera-detection
```

The detector opens on Benchmarks by default and provides four explicit development routes:

```text
http://localhost:4040/dev/camera-detection/editor
http://localhost:4040/dev/camera-detection/ai
http://localhost:4040/dev/camera-detection/benchmarks
http://localhost:4040/dev/camera-detection/capture
```

The links and routes are mounted only in the development runtime, including the production-built local release at `https://dev.ferry.fyi`. JSON mutations and detector requests still pass through the owner-admin authorization boundary. `yarn container:up` starts the local processor container. **Detect** above a camera image now runs only that camera through the shared production OpenAI preparation, prompt, strict response validation, reuse, and lane aggregation workflow. It requires the dedicated camera key/model/preprocessor configuration and the approved private diagnostic store; it does not call the legacy YOLO `/detect-current-image` route.

Detect acquires the latest canonical live source for the displayed camera and uses saved reviewed polygons, not unsaved editor geometry or the possibly older benchmark raster. Save annotation changes before detecting. Lane classifications and exact acquired/prepared image evidence are retained in AI history; no vehicle bounding boxes are fabricated from occupancy classifications. The AI tab's **Run diagnostic** still runs the full diagnostic inventory. Both manual paths bypass timing/backoff gates but leave public results and automatic scheduling unchanged. Each click starts one run; polling, reauthentication, and page reloads never automatically replay it.

During an explicitly configured 24-hour shadow trial, the AI history instead shows the separate trial evidence and rejects manual starts and resets. Open `/dev/camera-detection/ai?review=trial`; the page skips idle history pages to select a retained image pair. Select a retained time and camera, and match the numbered tags to the exact prepared image. On desktop, Original is stacked above Prepared; mobile keeps the Prepared and Original tabs. Both display antialiased 1 CSS px vector lane borders at every fitted or enlarged scale. Original uses only the hash-verified frozen trial polygons and exclusions; Prepared uses continuous full-mask contours over clean pixels replayed from the exact retained source and frozen geometry; the replay must reproduce the stored annotated PNG hash before it is shown. This removes raster stairs and black erasure gutters without changing the model evidence. An unavailable or mismatched replay is shown explicitly, never replaced by the old pixel trace. Exact downloads remain unchanged. Tap either image to enlarge it. The first unanswered lane is highlighted automatically; tap a numbered lane to select it, or tap it again to restore all colors. Each answer advances to the next unanswered lane. Use the 1–5 keys (or E, L, H, F, U) for Empty, Low, High, Full, and Unreadable. The image and fill controls stay in view while the lane list scrolls. Use Fill remaining only for lanes you have independently inspected. The last answer automatically saves the complete blind labels to the owner-only server; the same-frame comparison appears only after the save is acknowledged. Failed saves keep the blind answers available for retry, including reload in the same tab. Saved labels reload across browsers, and conflicting answers never overwrite the first saved review. Existing browser-only reviews require explicit per-frame migration. After saving, press **Enter** or choose **Review next frame**. **Review next frame** samples uniformly from untagged, reviewable frames across all retained history pages, including newer and older batches. Tagged frames and missing image pairs are excluded. Repeated exact source/prepared pairs across runs receive only one sampling ticket; the refreshed owner-only review inventory covers the whole archive without replaying every batch. When no untagged frames remain, navigation stops instead of reopening tagged evidence. Enter keeps focused controls native and does not implicitly submit or retry a blind form. Choose unreadable when visibility is insufficient. Export is an optional backup; the trial report can score server-saved labels directly. Refreshing history, navigating, and reviewing do not trigger new inference. The ordinary AI evidence view also shows parsed lane results and terminal coverage in tables, with raw evidence available in expandable sections.

The scoped OpenAI action requires the app-served development route; standalone annotation recovery does not bypass owner authentication or borrow a generic API key. The legacy one-shot YOLO endpoint remains available for focused low-level tests. Its private processor URL is selected from `FERRY_DETECTOR_URL`, then `CAR_DETECTION_ENDPOINT`, then `http://127.0.0.1:8001/detect`; this is separate from the toolbar's OpenAI workflow.

All detector pages reuse the main app's tab-scoped owner token. A privileged request returning `401` triggers one Auth0 recovery through the app, using silent refresh first and sign-in only when the session requires it. A tab-local recovery snapshot preserves the exact page URL, editor polygons and unfinished edits, benchmark labels and focus, capture inputs, and selected AI history. A matching authorization return within 15 minutes retries only the exact interrupted annotation or benchmark save once; newer draft edits remain unsaved. Older or unconfirmed snapshots may restore local drafts but never initiate writes. AI runs, history resets, capture mutations, crop previews, and detector requests are not automatically resubmitted. A `403` owner denial or transient server failure never starts a login loop; a failed recovery stops until an explicit action retries it. Interactive sign-in is also limited to one attempt per recovery cycle. If workspace storage fails, the page stays open so work can be backed up instead of discarded.

The standalone debugger remains available for recovery or focused use:

```bash
FERRY_DETECTOR_URL=http://127.0.0.1:9001/detect yarn camera:polygons
```

App data file edited directly:

```text
shared/data/camera-detection-areas.json
```

## What's included

- All 61 Ferry FYI/WSDOT cameras from `shared/data/wsf-core.json`.
- Auto-loads `shared/data/camera-detection-areas.json` through the local server.
- **Save** writes annotations to the server's `shared/data/camera-detection-areas.json`. The button shows unsaved changes, **Saving…**, **Saved**, or **Retry save**. Saves are manual, duplicate submissions are blocked while saving, and edits made during a save remain unsaved until the next save.
- Reviewed checkbox for cameras that have been inspected, including cameras with no relevant ferry polygons. **Exclude from detection** independently saves `detectionEnabled: false`, retaining the review flag and polygons for QA while omitting the camera from future detection inventories. Save annotations to apply the setting; an already running frozen shadow trial is unaffected.
- Include polygons: `queue_lane`, `holding_lane`, `holding_lot`, `ferry_slip`.
- Exclusion polygons: intersections, driveways, crosswalks, parking, opposing lanes, or other ignore/break regions.
- Browser autosave on this computer.
- The editor stores its selected camera and **Show** filter in the URL, for example `/dev/camera-detection/editor?camera=9172&filter=hasIncludes`. Refreshing or opening a saved link restores the filtered camera list and selection after saved annotations load. If that camera is no longer in the filtered list, the first available camera is selected.
- Backup download/copy still available.
- Font Awesome controls use per-icon deep imports to generate a small standalone SVG sprite; the debugger does not load the full icon pack or Font Awesome browser runtime.
- Camera and benchmark images open fitted to the viewport, including after selecting or refreshing an image. **Original**, to the left of the zoom controls, restores native 1:1 size and resets panning; **Fit** restores the fitted view without refetching the image. Zoom out and zoom in remain together, alongside the benchmark polygon show/blink/hide control. Desktop users can hold Space or middle-drag to pan temporarily.
- The debugger stays within the browser window without document scrolling. The inspector, polygon list, previews, AI/capture content, and zoomed image scroll internally when needed. The canvas uses the remaining workspace height above benchmark controls, preserving the source image's proportions. Fitted images follow workspace resizing; **Original** and manual zoom remain at the chosen scale until **Fit** is selected again.
- Benchmark labeling hides every polygon except the active target. Its border blinks once per second by default.
- Polygon editing: click a polygon on the image or click Edit, drag vertices, click an edge to add a point, select a point and delete it. Hold Ctrl while dragging to snap continuously to the nearest boundary position on a different-colored polygon, including exclusions. Edge interiors and vertices are eligible, and the target switches as the cursor moves. Pressing or releasing Ctrl updates the point immediately; with no eligible target, dragging remains free and inside the image.
- Dragging a vertex shows a floating magnified source crop with thin polygon edges and a crosshair centered on the actual point, including snapped positions. It magnifies at least 4×, stays inside the viewport, and disappears when the drag ends or is cancelled. Off-image regions stay dark rather than stretching the source.
- Mobile image navigation: pinch with two fingers to zoom around the gesture midpoint.
- Detail editing: select a polygon, change Occupancy/Exclusion, type, id, or label, then click Apply details.
- Image labels use the polygon Label field, not the internal id.
- Selected polygons show only their white outline, translucent white background, and white label instead of a second colored overlay. Edit handles remain draggable without vertex numbers; finishing editing restores the polygon's normal color.
- Smaller overlays: thin borders, compact vertex dots, and smaller image labels.
- Polygon labels, their text outlines and spacing, polygon borders, vertex dots, and selected edit handles keep a fixed screen size through button zoom, Original, Fit, and pinch gestures. Zoomed overlays are redrawn at display resolution to avoid enlarged bitmap blur; saved polygon coordinates stay unchanged.
- Label placement: labels try to sit inside polygons and avoid overlapping earlier labels.
- Uses actual loaded image dimensions to avoid stretching stale catalog sizes.
- Saved frame sizes for unvisited cameras are retained. Only a successful image load for that same camera updates its dimensions; saving a different camera must not replace them with catalog defaults.
- **Detect** starts one selected-camera production OpenAI diagnostic with native-scale masking/cropping, the shared prompt and strict response validation, unchanged-image reuse, and physical-lane aggregation. Results and retained evidence appear without inventing vehicle boxes. **Clear** dismisses the displayed results; it does not delete retained diagnostic history.
- **Crop preview** uses the polygons last persisted by **Save**, not browser drafts. It shows the exact acquired source alongside the native-scale masked/rotated crop, dimensions, rotation, and lane IDs. It does not invoke YOLO or OpenAI and does not require a model key.
- A saved/live dimension mismatch remains a validation error, with both sizes and a **Refresh image → Save** recovery message. The preview never silently rescales polygons or bypasses the geometry check.
- Disconnected masked regions are cropped and rotated individually, then packed with small gutters when that reduces final annotated image area. Preview and AI history show per-region rotations and source/output bounds; touching lanes and split-lane IDs retain their original identity. No region is downsampled.
- Crop outlines retain both colors along shared or coincident lane boundaries. Only thin boundary ink is drawn inside the target mask when necessary; lane interiors are not filled or shaded.
- The **AI** tab runs one immediate isolated iteration of the server camera loop. It requires the dedicated server camera key, explicit model, and preprocessor configuration but does not require automatic scheduling to be enabled. Clicking **Run** can incur provider charges.
- AI history retains source/prepared images, exact submitted requests, sanitized responses, classifications, and combined lane state across reloads and development-server restarts. Later runs reuse this separate diagnostic state. **Reset history** requires typed confirmation and removes only diagnostic evidence/state; it does not reset scheduled or public detector results.
- Benchmark mode loads immutable test or control frames from `benchmarks/camera-detection`.
- Each benchmark polygon can be labeled `empty`, `minority_full`, `majority_full`, or `full` and saved to `benchmarks/camera-detection/labels.json`.
- **All empty** speeds up negative-control labeling without creating vehicle counts.
- The top-level **Capture** tab starts bounded background recording sessions from the detector. Select enabled cameras and set any two of image limit, time limit, or interval; the third value is calculated automatically.
- Capture run cards show stored, duplicate, failed, and imported file counts. Stop active runs, copy unique completed frames into the benchmark labeling set, then delete the raw session when it is no longer needed.

## Workflow

1. From the repo root, run `yarn container:up`, then `yarn start`, open the **Camera detection** admin tab, and follow the **Open polygon editor** link.
2. Pick a camera.
3. If the camera has no relevant ferry detection regions, check **Reviewed** and save.
4. Otherwise choose Occupancy or Exclusion.
5. Choose the polygon type.
6. Click **Draw polygon**.
7. Click around the exact boundary.
8. Click **Finish**. Adding a polygon marks the camera reviewed.
9. To change a saved polygon, click it in the image or click **Edit** on its card. Drag points, hold **Ctrl** during a drag to track the nearest different-colored polygon edge or vertex, click an edge to add a point, or select a point and click **Delete point**. Shift-clicking a point also deletes it when the polygon has more than 3 points. Change Occupancy/Exclusion, type, id, or label, then click **Apply details**.
10. Repeat. You can add multiple polygons per camera.
11. Click **Save** and wait for **Saved**. This writes `shared/data/camera-detection-areas.json` on the server. If saving fails, browser drafts and backup controls remain available; use **Retry save** after resolving the error.

## Benchmark labeling workflow

1. Open the top-level **Capture** tab and select the enabled cameras to sample.
2. Set any two schedule values. Image limit is per camera, time limit bounds the run, and interval controls each capture round. Start the run and leave the development server running.
3. When the run completes, select **Add to labeling**. Unique images are copied into `benchmarks/camera-detection/frames` and added to the test-frame manifest. Raw capture files remain isolated until you delete them.
4. Return to the top-level **Benchmarks** tab, then choose **Controls**, **Tests**, or **All** in the benchmark panel.
5. Select a stored frame; it loads immediately. Polygon editing is disabled in benchmark mode.
6. Select one ground-truth occupancy state for every green/colored queue or holding polygon. Each selection saves immediately and focuses the next unlabeled polygon or loads the next incomplete frame. Select the active state again to clear and save it without advancing.
   Keyboard shortcuts: `1`–`4` apply Empty, Sparse, Crowded, or Full; Left and Right move between polygons; Ctrl+Right skips the current frame.
7. Add frame notes for weather, glare, staleness, loading transitions, or ambiguity.
8. Use **All empty** only when every configured polygon is visibly empty.
9. Run **Detect** to classify the displayed camera's latest live frame through the production OpenAI pipeline; labels for the older benchmark raster remain independent and are not overwritten by these predictions.
10. Use **Save now** to flush pending edits or **Retry save** after a failed write. The control reads **Saved** when all label and note changes are durable.
11. Use **Next unlabeled** to jump to the next incomplete frame in the selected frame set.

## Rules

- Includes should only cover ferry queue lanes, holding lanes, holding lots, or ferry slips where spatial occupancy should be evaluated.
- Exclusions should cover intersections/driveways/crosswalks/breaks that split queue lanes or suppress false positives.
- Do not include parked cars, opposing traffic, normal through traffic, sidewalks, shoulders, side streets, or non-ferry lanes.

## Note

If you open `index.html` directly as a file, browsers block silent overwrites. Use a linked development route or `run-annotator.sh` for **Save** to overwrite the app data file.
