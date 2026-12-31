# Refresh the three-screen banner

Use the verified campaign from this refresh. For a banner-only request, reuse
the latest reviewed campaign in `store-metadata/{apple,google}/screenshot-manifest.json`.
Match the locale and app `fyi.ferry`. Check each selected file's dimensions and
SHA-256 against the manifest (Apple `shots[].file` and `jpegSha256`, Google
`images[].path` and `sha256`, relative to the store directory). Prefer retained
raw PNGs when available and verified. Identify reused JPEGs as exports and
retain their original provenance. Reuse needs no new emulator or Simulator run.

## Replace the screens

1. Save the pristine `client/static/images/social.png` and working files under
   `test-results/store-screenshots/RUN-ID/banner/`. This 1200 × 630 social card
   is the flattened master. Keep its teal background, ferry mark, exact name and
   tagline, and three angled phones. Replace **all three** old screen interiors.
   The current campaign uses cameras on the left, schedule in the center, and
   map on the right (`03-cameras`, `01-schedule`, `02-map`). Match scenes by
   content for other campaigns. Prefer the reviewed `iphone` set for the
   existing iPhone frames. Use corresponding native Android phone images when
   preparing an Android-specific composition.
2. Inspect the master and source screens with the image viewer. For the
   requested scripted refresh, use [the compositor](#exact-compositing) to
   insert the reviewed native pixels directly into the original phone frames.
   Preserve the actual UI and aspect ratios. Compare each rendered screen with
   its source at full size. Reject fabricated labels, altered data, stale screens,
   doubled system bars, private content, or broken masks and overlaps. Keep
   original listing screenshots separate from this promotional composite.
3. Export the reviewed master back to `client/static/images/social.png` and
   adapt the same artwork to each store's canvas. Extend the background and
   reframe the composition to fit the safe areas without stretching the UI.
   Keep the master, sources, edit instructions, shot order, run IDs, file
   hashes, output dimensions and visual review in the run evidence. The native
   helper's `verify` command covers native images only.

### Exact compositing

Use the bundled compositor for explicitly requested scripted edits. The first
command verifies the reviewed iPhone source hashes, original template and Apple
safe-area bounds without producing artwork. The second places the native JPEGs
into the angled screens and writes three exports and `banner.json` to a fresh
directory. The Apple export carries the same phones and lettering over an
extended contour background. Keep all key elements inside both preview crops.

```sh
node .codex/skills/store-screenshots/scripts/banner.mjs --check
node .codex/skills/store-screenshots/scripts/banner.mjs \
  --output test-results/store-screenshots/RUN-ID/banner/exports
```

The helper reads the pristine master from Git revision `07e09f04`. In a
shallow checkout use `--template FILE` with a matching original. Use
`--manifest FILE` for a different reviewed Apple campaign. Inspect the rendered
artwork before copying the exports to the paths below and replacing the social
card. Preserve the run's `banner.json` as the composition receipt.

## Export and inspect

Recheck linked specifications before each refresh. Use the target listing's
locale (default `en-US`). Decode each export to check its dimensions, file
format and absence of alpha. Inspect at listing size and in both Apple previews.

- [Google Play feature graphic](https://support.google.com/googleplay/android-developer/answer/9866151?hl=en)
  — `store-metadata/google/en-US/images/featureGraphic.jpg`, 1024 × 500 JPEG
  or use a 24-bit RGB PNG with the matching extension. Keep the focal point
  central and check for edge clipping and play-button overlays.
- [Apple universal creative asset](https://developer.apple.com/help/app-store-connect/reference/app-information/creative-assets-specifications)
  — `store-metadata/apple/en-US/creative-assets/banner.png`, 5244 × 2950 PNG
  without an alpha channel. Put key artwork in the 1402 × 962 safe area at
  (1921, 660). Extend the background to every edge. Preview both product page
  header and search results on iPhone and iPad in portrait and landscape.

## Upload only the requested placements

Check the current listing, locale, and existing artwork first. Reuse matching
uploads on retries. Preserve unrelated metadata, tracks, screenshot sets and
other locales. The existing Apple and Play metadata publishers also change
listing copy and screenshots. For an isolated upload, use `banner_only=true`
in [Update App Store description](../../../../.github/workflows/update-app-store-description.yml)
or the console controls below. Leave the other metadata and signing options at
their defaults. Run the [banner helper](../../../../scripts/update-store-banner.mjs)
from the repo root to verify the reviewed exports locally.

```sh
STORE_BANNER_PLATFORM=google-play node scripts/update-store-banner.mjs --check
STORE_BANNER_PLATFORM=apple node scripts/update-store-banner.mjs --check
```

Use a reviewed ref containing both the workflow and artwork. Commit and push
only when authorized. Dispatch once per platform with `apply_changes=false`
first. Compare the selected export's SHA-256 with the reviewed file. Play checks
the local graphic. Apple also inventories existing iOS versions. Set
`version_name` to the exact existing editable draft for Apple placement.
With upload authorization, repeat with `apply_changes=true`. Omitting the Apple
version on apply uploads only to Asset Library and leaves both wells pending.
Inspect `test-results/store-banner/report.json` in the workflow artifact even
on failure. Check the current provider state before retrying an uncertain write.
An occupied Apple well with different artwork requires the console workflow.

- **Google Play** — In the main store listing, replace only the localized
  **Feature graphic** and save. The [Publishing API image type](https://developers.google.com/android-publisher/api-ref/rest/v3/AppImageType)
  is `featureGraphic`. For an API edit, compare the staged SHA-256 and validate.
  [Committing can trigger publication or cancel a review](https://developers.google.com/android-publisher/api-ref/rest/v3/edits/commit).
  Use the console draft when the API cannot save without sending changes for
  review. Confirm the saved graphic in a fresh listing read.
- **Apple App Store Connect** — In the existing editable iOS localization,
  open Product Page Information → **Header and Search Results**. Upload the
  universal PNG once as a creative asset, select it for **Header**, enable
  **Use header asset in search results**, then save. Alternatively, choose the
  same asset in both wells. Read back **both** placements and their processing
  states. For API use, discover valid groups via `appAssetLibraryRefData` and
  link the same `CREATIVE_ASSETS` image to `PRODUCT_PAGE_HEADER_ASSET` and
  `APP_STORE_SEARCH_RESULTS_ASSET` on the target localization.
  A live version requires approved artwork and a publish action. If placement
  is blocked, retain the upload in Asset Library and report each pending step.
  [Apple placement instructions](https://developer.apple.com/help/app-store-connect/manage-app-information/manage-your-app-store-assets)
  · [Placement API](https://developer.apple.com/documentation/appstoreconnectapi/placing-assets-on-your-app-store-surfaces)

Keep sanitized provider receipts with the local evidence. Report the locale,
asset IDs or hashes and observed status separately for Play, Apple header, and
Apple search. Distinguish library upload, saved placement, review, and public
visibility. An upload request covers saving the requested placements. Submit
for review or publish only when separately requested.
