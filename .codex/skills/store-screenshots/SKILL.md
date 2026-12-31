---
name: store-screenshots
description: Refresh Ferry FYI native store screenshots and the three-screen social banner. Prepare and, when requested, upload the Google Play feature graphic and Apple App Store product page header and search results artwork.
---

# Store screenshots

Produce ordered, opaque JPEG screenshot sets from the actual `fyi.ferry` native
app, retaining original PNG captures and per-image provenance. Run from the repo
root. By default, also refresh the three screens in `client/static/images/social.png`
and export the same banner for Google Play and both Apple placements.

For a **banner-only refresh**, reuse the latest reviewed campaign and go directly
to [the banner runbook](references/banner.md). For an upload of an existing
banner, verify the requested exports and follow the placement steps there.
An explicit upload request in the conversation authorizes those slots. Otherwise
prepare local files. Keep review submission, publication, and app releases
separate. Never dispatch `Publish apps` for a listing image.

## Prepare

1. Read [the capture runbook](references/capture.md). Check its linked official
   store specifications before each refresh; the checked-in profiles are a
   repeatable starting point, not a complete catalogue of store requirements.
2. Inspect `git status --short`, the requested build, and any existing screenshot
   sets. Preserve an existing campaign's shot selection/localization when supplied.
   Otherwise use the six public screens in `scripts/recipe.json`, `en-US`, light
   appearance, portrait, and the Seattle → Bainbridge route. This is a new default
   recipe, not a reconstruction of the current live listings.
   For a different campaign, copy `scripts/recipe.json` to the run directory and
   adapt its ordered shot IDs, paths, states, or device profiles. Pass
   `--recipe /path/to/recipe.json` and `--locale TAG` to both capture and verify.
   The shared default remains intact; match the locale to the actual app UI.
   For an Android-only run, verify all three Android profiles together using the
   command below. A phone-only run is partial unless the user explicitly requests
   only phone assets. Apple recipes allow 1–10 scenes, Google phone recipes 2–8,
   and the bundled Android tablet profiles 4–8.
3. Record the actual installed native version/build, source ref (and dirty files
   if built locally), data host, device/OS, theme, language, timezone, and any
   scene-state choices in `run-notes.md` in a fresh output directory. Use
   `test-results/store-screenshots/<run-id>` so generated assets stay ignored.
   Keep credentials and private account data out of that directory.
4. Use the **Android emulator on the Windows host** for Android captures and the
   **code instance on the Mac** for iPhone/iPad builds and Simulator captures.
   Follow the runbook's host-specific preparation and artifact handoff. Check
   those existing environments before declaring a tooling blocker; missing
   emulator/Xcode tools in this Linux checkout do not establish one.
   Capture Android phone, 7-inch tablet, and 10-inch tablet by default, including
   Android-only refreshes. Use separate native tablet AVDs with appropriate
   physical size and density; verify their Android smallest-width configuration
   and capture the actual tablet layout. A phone screenshot resized or copied
   into a tablet directory does not satisfy a tablet profile.
   For an Apple refresh, capture iPhone and iPad; the Xcode target supports device
   families `1,2`. Inspect any other existing store slots before claiming a
   complete listing refresh; unsupported sizes
   need additional native profiles.

## Capture

The helper uses the existing `@playwright/test` Chromium installation only to
decode images and export JPEGs at their original resolution. It does not use
browser emulation to impersonate a native app. No new dependencies are required.

```sh
node .codex/skills/store-screenshots/scripts/screenshots.mjs list
yarn test:e2e:install
```

Navigate the native app to **one shot at a time**, following the recipe's path
and visible-state instructions. Wait for fonts, ferry data, map tiles, camera
images, and transitions to finish. Inspect the visible native screen, then run:

```sh
node .codex/skills/store-screenshots/scripts/screenshots.mjs capture \
  --profile android-phone --device emulator-5554 --shot 01-schedule \
  --build 'VERSION (BUILD) / SOURCE-REF' \
  --output test-results/store-screenshots/RUN-ID
```

Replace example device/build/run values with observed values. For iOS, use
`--profile iphone` or `--profile ipad` and an explicit Simulator UDID from the
Mac code instance. The direct Android command requires `adb` connected to the
Windows-host emulator; when using Windows `adb.exe`, follow the runbook's native
PNG import path because the helper invokes `adb` by name. Repeat
after navigating to each remaining shot; do not loop capture commands on an
unchanged screen. Device navigation is a separate UI step, not automated by the
helper. Use available native UI controls/automation; if unavailable, report that
blocker instead of pretending capture completed.

For an existing native PNG from a physical device or another capture host, use
the same command with `--input /path/to/capture.png`. `--device` then describes
the source device. Keep the original capture and its timestamp, SHA-256, device,
and installed build for the [verification evidence index](references/capture.md#verification-evidence).
Wrong dimensions fail rather than stretching the image.

Each capture writes under `<output>/<store>/<locale>/<profile>/` (`en-US` by default):

- `raw/<shot>.png`: original native capture
- `<shot>.jpg`: opaque JPEG, unchanged dimensions, white alpha background
- `<shot>.json`: capture time when known, export time, declared build/device,
  source method, SHA-256 hashes

Existing artifacts are never overwritten. To retake a shot, use a fresh run
directory and recapture the set, preserving the previous run for comparison.

## Verify native screenshots

```sh
node .codex/skills/store-screenshots/scripts/screenshots.mjs verify \
  --output test-results/store-screenshots/RUN-ID
```

Default verification requires every recipe shot for all five profiles: `iphone`,
`ipad`, `android-phone`, `android-tablet-7`, and `android-tablet-10`.
For an Android-only refresh, run:

```sh
node .codex/skills/store-screenshots/scripts/screenshots.mjs verify \
  --output test-results/store-screenshots/RUN-ID \
  --profile android-phone --profile android-tablet-7 --profile android-tablet-10
```

Pass the campaign's `--recipe` and `--locale` when applicable. Complete Android
coverage means all three Android profiles passed together and every JPEG was
visually reviewed. A smaller profile check proves only those selected profiles;
report omitted form factors explicitly. Keep one route, locale, and native build
across the Android sets. Use `<output>/provenance.json` or pass `--provenance FILE`
to verify the original PNG evidence for imports and the AVD evidence for Android.
When extending an existing campaign, preserve its validated profile directories,
native source evidence, and receipts in the new run before adding profiles.

Verification checks the PNG and JPEG files, dimensions, hashes, receipt identity,
duplicate captures across profiles, and whether each decoded JPEG matches its
PNG within normal JPEG loss. It also checks that Android profiles ran one build
and that the 7-inch and 10-inch profiles have distinct tablet hardware. Review the
host records and every JPEG against the recipe for correct native content, loaded
data, safe areas, layout, and privacy. Record visual review and live-data differences
in `run-notes.md`. Evidence and file checks support operator attestation.

## Refresh the banner and hand off

After native verification, follow [the banner runbook](references/banner.md)
to replace the composited screens, inspect each crop, and prepare the Google
Play feature graphic and Apple product page header and search results. Respect
any narrower scope. Include the matching banner placements when an entire
listing refresh and upload is requested. A banner-only upload targets just
those requested placements.

Report output paths, installed builds/refs, profiles captured or reused, visual
and file checks, and any gaps. For uploads, report the verified state of each
placement and any pending review or publication. Supply the development
reference URL `https://dev.ferry.fyi/seattle/bainbridge` when relevant.

Changing only this skill/helper requires skill and helper checks, not rebuilding
the app. If app code is changed during a screenshot task, follow the repo's normal
checks and rebuild/restart requirements before capture.
