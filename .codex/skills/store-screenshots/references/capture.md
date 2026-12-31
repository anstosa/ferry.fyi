# Native capture runbook

## Store slots and devices

Checked against the official specifications on 2026-12-29. Recheck when running:

- [Apple screenshot specifications](https://developer.apple.com/help/app-store-connect/reference/app-information/screenshot-specifications): exact device sizes, no alpha, 1–10 images per size. The recipe uses iPhone Dynamic Island medium (1179 × 2556) and iPad 13-inch (2064 × 2752).
- [Google Play preview assets](https://support.google.com/googleplay/android-developer/answer/9866151?hl=en): the recipe uses six images per slot, 1080 × 1920 phone and 1440 × 2560 tablets, portrait 9:16, opaque JPEG, under 8 MB each. Tablet slots have separate captures even when their pixel dimensions match.

Examples of matching Apple simulators: iPhone 15 and iPad Pro 13-inch (M4).
Select by actual capture resolution, not just model name. Android AVDs must have
the corresponding display resolution and realistic density/physical screen size;
use separate 7-inch and 10-inch hardware profiles, not a phone resized into a tablet.
Configure these in Device Manager before capture. The helper rejects mismatched
dimensions and does not change device display settings.

Android refreshes include phone, 7-inch tablet, and 10-inch tablet by default.
Use dedicated tablet AVDs, retaining each AVD's physical-size/density settings in
the run notes. For the bundled 1440 × 2560 portrait tablet profiles, a 7-inch
display has approximately 420 physical dpi and a 10-inch display approximately
294 physical dpi; suitable logical densities are 360 and 240 respectively,
yielding smallest widths of 640 dp and 960 dp. Confirm the actual configuration
with serial-specific `adb shell wm size`, `adb shell wm density`, and
`adb shell am get-config` before capturing. Android must select a tablet layout
(smallest width at least 600 dp). Do not resize the phone AVD or reuse its image
for either tablet slot. AVDs may reuse the installed compatible system image and
the same APK; tablet captures must come from their own native app instances.

Existing tablet hardware presets are also suitable: Nexus 7 (2013) captures at
1200 × 1920 in portrait and Nexus 10 at 1600 × 2560 after rotating to portrait,
both at logical density 320 (smallest widths 600 dp and 800 dp). For these,
adapt a run-specific recipe to the actual native dimensions and record their
16:10 aspect ratio; the bundled profiles use the store's recommended 9:16 format.
Keep native pixels unchanged and check the intended listing's requirements.

Do not infer additional distribution targets from the existence of an SDK. If
the listing requires foldable/desktop/other slots, inspect their current official
requirements and add matching native captures/profiles explicitly. Keep the
[banner exports](banner.md) separate from native screenshot sets.

## Native build preparation

Use the Android emulator on the Windows host for Android and the code instance
on the Mac for iPhone/iPad. This Linux checkout can coordinate the run and collect
assets; it does not need its own emulator or Xcode installation. Discover the
existing configured host access and Mac code instance rather than guessing host
addresses or credentials. Check those environments before reporting a blocker.

Use Node 24, Yarn classic, the repo's existing local environment, and the desired
source checkout on each capture host. The native wrappers read `.envrc` and
platform overrides; inspect the configured data host without printing secrets.
Reuse an installed matching build when possible. Otherwise build on the
appropriate host, without publishing or changing version names.

### Android on the Windows host

Use the existing Windows AVD through the host's WSL environment. Select a matching
AVD explicitly with `ANDROID_AVD_NAME` when needed. The repo's launcher discovers
the Windows SDK under `/mnt/c/Users/*/AppData/Local/Android/Sdk`, reuses a booted
emulator, or starts it through PowerShell. Confirm its reported platform is
`windows` and check the selected device's dimensions before capture.
The launcher can reuse an already booted emulator, so confirm its AVD name with
serial-specific `adb emu avd name`; explicitly launch/select each missing tablet
AVD rather than assuming `ANDROID_AVD_NAME` changed an existing phone instance.
When WSL interop is absent from the shell environment, discover and verify an
existing `/run/WSL/*_interop` socket and set `WSL_INTEROP` for that session before
invoking Windows tools.

Capture tablets sequentially when running several AVDs strains host memory.
If the Windows emulator window crashes in Qt/OpenGL startup, a dedicated capture
AVD may run with `-no-window -gpu host`; this still runs the native Android app
and exposes its framebuffer through adb. Verify orientation and smallest width
again after reboot. Review map roads, labels, and route lines as well as vessel
markers: software rendering can leave an incomplete map despite a working app.
Do not export that incomplete scene or replace it with a browser capture.

```sh
# run from the repo root in the Windows host's WSL environment
IFS='|' read -r platform serial sdk_root < <(scripts/with-android-env.sh scripts/start-android-emulator.sh)

# only when the emulator needs the requested build
yarn build:android:ci
scripts/with-android-env.sh scripts/install-windows-android-app.sh "$sdk_root" "$serial"
"$sdk_root/platform-tools/adb.exe" -s "$serial" shell dumpsys package fyi.ferry
```

Navigate and inspect each scene in that Windows emulator. The capture helper
invokes `adb`, not `adb.exe`; use a configured `adb` connection to the Windows
emulator, or capture a native PNG with Windows `adb.exe` and import it with
`--input`. Preserve PNG bytes: use binary-safe subprocess output or device-side
`screencap` followed by `adb.exe pull`, not text redirection in Windows PowerShell.
Record the Windows device serial, installed build, source ref, actual capture
time, and data host alongside each imported image. Retain the selected AVD's
`config.ini` and the outputs of the serial-specific `emu avd name`, `shell wm size`,
`shell wm density`, and `shell am get-config` commands for the evidence index.
Local Linux `adb devices` failing or hanging is not evidence that the Windows
emulator is unavailable.

### iPhone and iPad in the Mac code instance

Use the existing code instance on the Mac to build, navigate, inspect, and capture
the iOS app with Xcode and its installed Simulator runtimes. Give that instance
the requested source ref and relevant local changes, the skill, the same run ID,
recipe/localization, and required iPhone/iPad profiles. Confirm its checkout and
installed builds rather than assuming they match this Linux checkout.

```sh
# run from the repo root in the Mac code instance
xcrun simctl list devices available
yarn build:ios
npx cap run ios --no-sync --target SIMULATOR-UDID
```

Run these from the repo root, separately for each device. The build commands
already perform Capacitor sync. Check `git status --short` afterward and preserve
unrelated changes; do not commit generated native changes without authorization.
If Xcode cannot find an existing locked package version, use the
[isolated package-resolution diagnostics](../../../../docs/ios-testflight-automation.md#local-package-resolution-diagnostics)
before changing dependency pins. Reuse the successful package directory and
SCM settings for the native build; binary-framework downloads can take several
minutes after package checkouts finish.
For a staged source handoff, include the Capacitor-generated
`ios/App/App/config.xml`, `ios/App/App/capacitor.config.json`, and
`ios/App/App/public/` from the supported build/sync output. Xcode requires these
ignored resources as well as the tracked project; a Git archive alone omits them.
The helper needs the running Android serial, such as `emulator-5554`, or an
explicit iOS Simulator UDID. Run it in the environment with the corresponding
native tooling, or use its native PNG import path.

### Collect the host outputs

Transfer each entire output profile directory from the Windows host and Mac code
instance into the common run directory, including raw captures and receipts.
Merge their run notes with actual host/device/build provenance before final
verification. Transfer the original imported PNGs and device evidence too. Use
the same recipe and locale throughout. Preserve prior runs.

If the Windows emulator or Mac code instance cannot be reached through existing
configured access, record the specific connection or tooling blocker and continue
the available platform. Missing access is not permission to provision a machine,
use someone else's device, publish a build, or substitute a browser screenshot.

## Consistent scene setup

Use a dedicated test simulator/emulator, `en-US`, America/Los_Angeles, light
appearance, standard font scaling, portrait, and no private account. Set those
through OS/app settings; record actual values. Keep system bars visible and clean,
keyboard closed, permissions resolved, and overlays dismissed. Do not wipe an
existing device or alter a person's settings implicitly.

For an iOS test Simulator, a clean status bar can be set with:

```sh
xcrun simctl status_bar SIMULATOR-UDID override \
  --time '9:41' --dataNetwork wifi --wifiMode active --wifiBars 3 \
  --batteryState charged --batteryLevel 100
```

Restore it afterward with `xcrun simctl status_bar SIMULATOR-UDID clear`.
For Android, use emulator UI settings to suppress notifications and show a full
battery; avoid global `adb` commands without an explicit serial.

Navigate from the native Home screen to Seattle → Bainbridge, then use the route
menu for the remaining recipe tabs. Paths in `recipe.json` identify the screens;
they are not a promise of working OS deep links. A browser reference for the same
route is <https://dev.ferry.fyi/seattle/bainbridge>. Resolve a route change in
`shared/lib/ssrRoutes.ts` / `client/routes.tsx` rather than guessing URLs.

Use live data by default and record the capture time/data host. Capture during an
operating period so departures are meaningful. Wait for current content instead
of hiding service warnings or inventing capacity values. To reproduce composition
exactly, reuse a previously documented test-data setup on an isolated stack; do
not change production or the shared development database just for screenshots.
The helper does not seed data, freeze the application clock, or log in.

The default public set avoids tickets, account details, purchases, and location
permissions. If the requested campaign needs private/native-only features, use
authorized demo data and explicit scene instructions; never expose a redeemable
barcode, token, email address, real location history, or private notification.

## Capture mechanics and review

The helper calls `adb -s SERIAL exec-out screencap -p` or
`xcrun simctl io UDID screenshot --type=png FILE`, then exports a same-size JPEG
using an off-screen canvas. It retains the PNG for review. Receipts distinguish
`exportedAt` from `capturedAt`; imports have a null capture time, so record the
source image's actual capture time in the evidence index. Confirm the `--build`
label against the installed app and build artifact. A live-data refresh means two
valid runs can have different hashes.

Inspect every JPEG with an image viewer. Check that the intended native tab and
data are shown, all controls fit, no content is under system bars, camera/map
content loaded, and the layout is appropriate for the actual device. The helper's
checks prove file integrity and recipe coverage, not visual correctness. Browser
inspection is only needed if investigating rendered web behavior; follow the
repo's browser verification workflow in that case.

After visual review, keep only the ordered `.jpg` files selected for a future
upload, with `raw/`, receipts, and `run-notes.md` as supporting evidence. Record
alt text from each shot's actual contents for the upload handoff. Use the
[banner runbook](banner.md) to refresh the composite from these reviewed
screens. For separately requested app releases, follow the existing
[iOS](../../../../docs/ios-testflight-automation.md) and
[Android](../../../../docs/android-release-automation.md) release guides.

## Verification evidence

Create `provenance.json` in the run directory or pass its path with
`verify --provenance FILE`. Resolve evidence paths relative to that JSON file.
Use the original native host records as sources for the index. Keep those
records and the imported PNGs even when reusing older exports.

- Under `imports[profile][shot]`, record `file` (the retained original PNG),
  `capturedAt` (ISO timestamp with zone), `sha256` (original PNG checksum),
  `device`, and `build` (the exact labels in the export receipt). Set
  `captureRecord` to the original native capture JSON. Preserve the original
  PNG filename and recorded timestamp when transferring it. Direct `adb` and
  `simctl` captures use their receipt time.
- Under `android[profile]`, record `captureHost: "windows"`, the observed
  `serial`, selected `avd` name, exact installed `build` label, and the unedited
  `wmSize` and `wmDensity` command output. For tablets also include the
  unedited `configuration` from `am get-config` and `hardwareFile` pointing
  to the retained AVD `config.ini`. The receipt's device label is either the
  exact serial or a label containing both the AVD and serial as separate words.
  A phone with only the `wm` output uses its calculated portrait width in dp.

For an Android import, use the Windows capture manifest array with one entry
per `profile` and `shot`, its `rawSha256`, and `nativeCaptureEvidence` entries
with the original `path` and `capturedAt`. For an Apple import, retain the
Mac scene record with `remotePath`, `capturedAt`, and `sha256`. Record `shot`
on new Mac captures. Older Mac records identify the scene by filename.
Keep `device` and `build` in both record types when available.

Verification checks the native capture record and original PNG against the export receipt, compares
the decoded PNG and JPEG in place, and checks for repeated raw or exported images
across profiles. Tablets must report portrait mode and a smallest width of at
least 600 dp. Match the retained AVD hardware settings to the native display and
use distinct tablet hardware configurations. Sequential emulators may reuse a
serial. The operator confirms the physical size class, capture host, and
installed app from the retained records.
