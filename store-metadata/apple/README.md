# Apple listing and TestFlight metadata

`en-US/description.txt` is the canonical App Store description. Preserve the Apple Supporter pricing, renewal, account, restore, privacy and EULA disclosures when editing it. Release-specific App Store What's New and TestFlight What to Test text live in `en-US/release-notes/VERSION.txt` and `en-US/testflight/VERSION.txt`.

The six ordered iPhone and six ordered iPad JPEGs in `en-US/screenshots/` are the original native exports from capture run `20261230T045558Z`. `screenshot-manifest.json` records their hashes, original capture times, source commit and visual review. The native Simulator wrapper reported 2.8 (17); the app source was `da37704bfd974996b24a6c6971fef98ea4b243ac`, the same app source used by the iOS 3.8 TestFlight build. The screenshot capture used the development API. The signed TestFlight build uses the production release configuration.

## Run the existing metadata workflow

Use **Update App Store description** (`update-app-store-description.yml`) from the exact metadata branch/ref. Its original description-only behavior remains the default. Enable `update_release_assets=true` for the complete path, select `scope=listing`, `testflight` or `all`, and provide the explicitly confirmed version. TestFlight scope also requires the exact uploaded build number.

Start with `apply_changes=false` to validate all 12 local JPEGs and inspect the exact app/version through App Store Connect without writing. Set `apply_changes=true` to apply the requested surfaces. Enable `create_version_if_missing=true` only when the requested new App Store draft is authorized. The workflow uses existing repository Actions credentials and removes its temporary key after execution. It retains a public JSON audit artifact; it does not export signing credentials.

Listing updates create a manual-release draft when explicitly allowed, update and read back the `en-US` description and What's New, then upload and verify both screenshot sets. Apple’s current Asset Library API supplies the accepted image specifications and placement group IDs. All desired images finish processing before existing screenshot placements change; previews, other display groups and other locales are retained. Image files remain in Apple's asset library when an obsolete draft placement is replaced. The exact ordered result is read back.

TestFlight updates target only the specified iOS version and build number. The script waits for processing, stores and reads back What to Test, and verifies availability through an existing internal group. It reuses an already linked/automatic group, or a sole configured internal group. Ambiguous groups, absent groups, export compliance and failed processing are reported as blockers. It does not add testers, create groups, answer export compliance, request external review, submit the App Store version or publish it.

App Store draft screenshots do not replace TestFlight invitation screenshots immediately: Apple uses the latest approved App Store version for that display. The new draft screenshots will be ready for the separate public App Store submission.

## Local validation

```sh
NODE_ENV=test yarn vitest run \
  tests/scripts/apple-store-metadata.test.ts \
  tests/scripts/update-app-store-description.test.ts \
  tests/scripts/update-app-store-screenshots.test.ts \
  tests/scripts/update-testflight-metadata.test.ts
```

The checks cover the actual JPEG dimensions and hashes, complete native profiles, authenticated API requests, multipart binary uploads, processing failures, placement order, exact build identity, internal-group boundaries and read-back verification. Local tests do not establish that a live App Store Connect update succeeded; inspect the retained workflow audit and Apple state after dispatch.

Official references: [App Asset Library migration](https://developer.apple.com/documentation/appstoreconnectapi/migrating-to-the-app-asset-library), [image uploads](https://developer.apple.com/documentation/appstoreconnectapi/uploading-and-managing-image-assets), [placement ordering](https://developer.apple.com/documentation/appstoreconnectapi/placing-assets-on-your-app-store-surfaces), [TestFlight information](https://developer.apple.com/help/app-store-connect/test-a-beta-version/provide-test-information).

## Repair push signing

The same workflow has a separate `repair_profile` operation, gated by `apply_changes=true`. It resolves only `fyi.ferry`, preserves the existing Apple team and distribution certificate, and ensures the App Store profile includes production Push Notifications. It never creates or revokes a signing certificate. Apple requires a team API key with permission to manage identifiers and profiles.

Provide a temporary RSA public key through `profile_encryption_public_key`. The repair artifact contains only a sanitized report and an RSA-OAEP/AES-GCM encrypted profile envelope. Keep its private key outside Git. After verifying the report and decrypting locally, replace only the existing `IOS_PROVISIONING_PROFILE_BASE64` repository Actions secret through protected stdin, then rerun the explicitly confirmed iOS version. Do not upload an unencrypted profile or API key as an artifact.

An App Store Connect response that an agreement is unsigned or expired is an account blocker, not a retryable upload error. Have the Account Holder review the applicable agreement; do not infer which agreement is missing or accept legal terms through this automation.

The live placement API can return `ACTIVE` even though Apple's OpenAPI 4.6.1 lists only processing, failure and parent-state values. The uploader accepts that compatibility case only after exact processed-image, draft localization, device-group and display-order verification, and only without placement state details. Remove this special case when Apple's documented response contract covers its readiness state; all other unknown or failure states remain errors.
