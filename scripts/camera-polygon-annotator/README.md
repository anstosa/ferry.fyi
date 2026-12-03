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

The links and routes are mounted only when `NODE_ENV=development`. JSON mutations and detector requests still pass through the owner-admin authorization boundary. `yarn container:up` starts the local detector container. The app uses `FERRY_DETECTOR_URL` when set, otherwise the stack's `CAR_DETECTION_ENDPOINT`, then falls back to `http://127.0.0.1:8001/detect` for host development.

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
- Reviewed checkbox for cameras that have been inspected, including cameras with no relevant ferry polygons.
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
- **Detect vehicles** crops to include polygons, blacks out exclusion polygons, and overlays only countable returned boxes. Use **Clear detections** to remove the active overlay.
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
9. Run **Detect vehicles** to overlay detector signals for comparison; labels remain independent of predictions.
10. Use **Save now** to flush pending edits or **Retry save** after a failed write. The control reads **Saved** when all label and note changes are durable.
11. Use **Next unlabeled** to jump to the next incomplete frame in the selected frame set.

## Rules

- Includes should only cover ferry queue lanes, holding lanes, holding lots, or ferry slips where spatial occupancy should be evaluated.
- Exclusions should cover intersections/driveways/crosswalks/breaks that split queue lanes or suppress false positives.
- Do not include parked cars, opposing traffic, normal through traffic, sidewalks, shoulders, side streets, or non-ferry lanes.

## Note

If you open `index.html` directly as a file, browsers block silent overwrites. Use a linked development route or `run-annotator.sh` for **Save** to overwrite the app data file.
