# Google Play metadata

The en-US description, release notes, and screenshot image directories are the Android listing assets for fyi.ferry. Android 3.8 targets internal testing.

The 3.7 baseline is 45833c333ff4df947e6fb949f98d6f716801bfd5, published by https://github.com/anstosa/ferry.fyi/actions/runs/38267340451. Android 3.8 (263640349) was published to internal testing from da37704bfd974996b24a6c6971fef98ea4b243ac by https://github.com/anstosa/ferry.fyi/actions/runs/52673848033.

Release notes describe the changes since 3.7: eligible PDF/email ticket imports, saved-ticket swiping, multi-device and locked-phone crossing alerts, clearer sailing summaries, camera freshness, galley hours, and route-wide ticket navigation. Photo scanning, custom fares, and forecasts are existing features reflected in the full description.

The screenshot manifest binds 18 reviewed JPEGs to their original native Windows Android captures and source ref. There are six shots in each of phoneScreenshots, sevenInchScreenshots, and tenInchScreenshots. Their original PNGs, device evidence, capture times, and receipts remain in test-results/store-screenshots/20261230T020555Z. The installed screenshot APK was 2.8 (263640120) built from the same application source as the requested 3.8 release. The version label and production API host differ between that development capture APK and the signed Play build.

This directory contains public listing assets only. Keep Play credentials in the existing GitHub Actions secret PLAY_SERVICE_ACCOUNT_JSON, never in Git. Metadata publication updates the selected existing internal release notes, the en-US full description, and these three screenshot sets; it must preserve the listing title, short description, other languages, and every track's release versions/status.

Google may review store listing changes before they become visible. Report the observed state. No app production rollout is authorized by these metadata files.

## Validate and apply

Run `PLAY_VERSION=3.8 node scripts/update-play-store-metadata.mjs --check` without credentials to verify the text limits, all three form factors, scene ordering, native dimensions in the manifest, and original JPEG hashes.

After explicitly authorized commit/push of the metadata files and publisher to a separate branch, dispatch the existing `update-app-store-description.yml` workflow on that branch with `platform=google-play`, `version_name=3.8`, `update_release_notes=true`, and `create_version_if_missing=false`. The Google job uses the existing Play publishing secret and does not build or promote a new app bundle. The default platform remains Apple for existing callers.

The publisher requires exactly one completed internal release named 3.8, preserves its version codes/status, and snapshots all tracks. It preserves the listing title, short description, and release-note languages other than en-US. All 18 images are uploaded inside one uncommitted edit before staged hash/order checks and validation. It records before/staged/commit/after state as an Actions artifact and verifies a fresh API snapshot after commit.

Both modes use `ERROR_IF_IN_REVIEW` to stop when Play has an active review. By default, the commit sets `changesNotSentForReview=true`. If Play requires automatic review submission, check the pending changes in Play Console Publishing overview and get explicit authorization to submit them before dispatching with `submit_for_review=true`. This option omits the save-only flag. Play may submit other pending changes with the listing edit.

After a successful API readback, check Play Console Publishing overview for review and publication status. Active reviews and permission failures block the update.

Do not commit the unrelated store-screenshots skill as part of this metadata update, and do not push these workflow/assets changes to production merely to run the metadata publisher.

To isolate a listing-permission failure, dispatch with `update_release_notes=false`. That mode updates only the description and three screenshot sets while leaving every track and all release notes unchanged. It still validates the edit, checks staged hashes/order, and verifies the saved state. A successful listing-only run does not complete a blocked release-note update.
