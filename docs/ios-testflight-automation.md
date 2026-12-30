# iOS TestFlight release automation

The iOS job in the `Publish apps` workflow builds a signed IPA and uploads it to
App Store Connect for TestFlight. It never submits an App Store release for
review or publishes directly to customers.

## One-time configuration

1. Create the `fyi.ferry` App ID and an App Store Connect app record.
2. Create an **App Store Connect API key** with the App Manager role or higher.
3. Create an Apple Distribution certificate and an App Store provisioning
   profile for `fyi.ferry`.
4. Add these repository Actions secrets:
   - `APP_STORE_CONNECT_API_KEY_BASE64`: the `.p8` API key encoded as one line:
     `base64 < AuthKey_<KEY_ID>.p8 | tr -d '\n'`
   - `APP_STORE_CONNECT_API_KEY_ID`: the API key ID.
   - `APP_STORE_CONNECT_ISSUER_ID`: the API issuer ID.
   - `IOS_DEVELOPMENT_TEAM_ID`: the Apple Developer team ID.
   - `IOS_DISTRIBUTION_CERTIFICATE_BASE64`: the `.p12` distribution certificate
     encoded as one line: `base64 < distribution.p12 | tr -d '\n'`
   - `IOS_DISTRIBUTION_CERTIFICATE_PASSWORD`: the `.p12` export password.
   - `IOS_PROVISIONING_PROFILE_BASE64`: the App Store profile encoded as one
     line: `base64 < ferry-fyi.mobileprovision | tr -d '\n'`
   - `SENTRY_AUTH_TOKEN` (recommended): a Sentry organization token with
     release artifact upload access. When present, the build uploads JavaScript
     source maps and the archive's dSYMs for readable native crash reports.
5. Ensure the repository Actions variables used by the production web build are
   set, including Auth0, Firebase, Mapbox, analytics, Sentry, and `BASE_URL`.

The distribution certificate and profile must belong to the same Apple
Developer team and profile the `fyi.ferry` App ID. Never store the `.p8`,
`.p12`, profile, or passwords in Git.

The app initializes the official Sentry Capacitor SDK with native crash and app
hang reporting enabled. TestFlight builds upload dSYMs to the existing
`ferry-fyi/web` Sentry project when `SENTRY_AUTH_TOKEN` is configured;
`SENTRY_DSN` remains a repository Actions variable and the auth token remains a
secret.

Before the first advertising-enabled store build, complete the App Store
Connect declarations in `docs/app-store-advertising.md`. Repeat that checklist
whenever advertising selection, measurement, sharing, creative formats, or
surfaces change.

## Releasing

Use either trigger:

- Push a tag such as `ios-v1.0`; the tag suffix becomes the iOS version.
- Run **Publish apps** from the Actions tab, choose **ios** (or **both**), and enter a version name.

The normal build job derives a UTC build number using `date -u +%y%j%H%M`
(two-digit year, day of year, hour, and minute). Read the actual number from the
**Derive iOS version** step or the signed IPA; a workflow run ID is not a build
number. iOS releases are serialized. The workflow retains the signed IPA as a
30-day Actions artifact named `ferry-fyi-ios-VERSION-BUILD` before uploading debug
symbols and publishing to App Store Connect. Apple still processes the upload
before it is available to TestFlight testers.

### Recover a signed IPA after a failed upload workflow

Use this path when **Build signed iOS archive**, **Export signed IPA**, and
**Upload IPA artifact** all succeeded, but **Publish to TestFlight** was skipped.
The source must be a completed, failed **Publish apps** manual dispatch from this
repository. Recovery preserves the signed version and build; it does not rebuild
the app, change the certificate, or create a newer build number.
The version must use publication history's canonical `MAJOR.MINOR` format, such
as `3.8`, without leading zeros.

1. Inspect the source workflow and its `ferry-fyi-ios-VERSION-BUILD` artifact.
   Confirm the exact version and build in the IPA match the intended release.
   Check App Store Connect and prior recovery attempts before proceeding. An
   accepted, processing, or already distributed build must not be uploaded again.
2. Run **Publish apps** from the release branch. Select **ios**, enter the exact
   `version_name`, and supply both `recovery_run_id` (the failed source workflow)
   and `recovery_build_number` (the signed build). Leave both recovery fields
   empty for a normal new build. Recovery does not support **android** or **both**.
3. Check the recovery job's source-artifact, signature, profile, and entitlement
   verification steps, then its **Publish to TestFlight** result. Recovery rejects
   mismatched or incomplete evidence before invoking the uploader. It also stops
   when a previous upload attempt makes delivery status uncertain; establish the
   actual Apple delivery state before deciding on any further release action.
4. After Apple processing, run the TestFlight metadata update for that exact build
   and verify `IN_BETA_TESTING` with the existing internal tester group. Upload
   acceptance alone does not prove tester availability.

For the completed 3.8 release, failed source run `52810867331` retained signed
build `263641819`; recovery run `52815742999` uploaded it, and metadata run
`52816628950` confirmed internal distribution. Those identifiers describe the
completed release and must not be reused to start another upload.

The saved IPA contains no archive dSYMs. Recovery cannot retroactively upload
those missing native symbols to Sentry. Normal builds upload the archive's dSYMs
using the locked Sentry CLI with `--wait-for 300`; do not combine that flag with
`--wait`.

## App Store description

The canonical U.S. English App Store description is
`store-metadata/apple/en-US/description.txt`. Keep the full listing there,
including the Ferry FYI Supporter benefits, renewal terms, account and restore
instructions, privacy policy, Ferry FYI service terms, and Apple standard EULA
link.

Run **Update App Store description** from the Actions tab with the exact App
Store version name. Inputs are validated before credentials are restored, and
`apply_changes=false` performs a read-only preflight. Explicitly set
`apply_changes=true` to write the selected operation:

- For the description only, leave `update_release_assets` and `repair_profile`
  disabled and keep `scope=listing`. The writer verifies the exact iOS version,
  editable draft, and `en-US` localization before updating text.
- For listing text, release notes, and screenshots, set `update_release_assets`
  and `scope=listing`. The committed campaign must include its declared native
  screenshot slots and reviewed provenance. Set `create_version_if_missing` only
  when an authorized new manual draft is needed.
- For tester-facing notes and existing internal groups, set
  `update_release_assets`, `scope=testflight`, and the exact `build_number`.
  TestFlight-only operations do not require public listing assets. Preflight
  reports build processing, export-compliance, or audience blockers without
  writing notes or assigning groups. Use `scope=all` only when both the listing
  and that exact TestFlight build are intended.
- For authorized push-profile repair, select `repair_profile`, explicit apply,
  and a temporary transport public key. Keep release asset updates disabled.
  The repaired profile preserves the existing distribution identity; its
  encrypted handoff is separate from a listing or TestFlight update.

The workflow does not submit the version for App Store review or release it.
Review the remaining age rating, privacy answers, review notes, subscription
products, and selected build in App Store Connect before a public submission.

## First release

After Apple processes the first build, add internal TestFlight testers in App
Store Connect. External TestFlight testers require Beta App Review. A public
release remains a separate, manual App Store Connect submission with product
metadata, privacy information, screenshots, review notes, and the selected
processed build.

## Local package-resolution diagnostics

If Xcode reports that a pinned Swift package version does not exist, compare its
upstream tag with the revision in `Package.resolved` first. A stale or incomplete
repository cache can omit a valid tag. Preserve the existing lockfile while
resolving in a fresh, isolated directory on the Mac:

```sh
ios_diagnostics="$PWD/test-results/ios-native-debug/RUN-ID"
mkdir -p "$ios_diagnostics"
GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 xcodebuild \
  -resolvePackageDependencies \
  -project "ios/App/Ferry FYI.xcodeproj" \
  -scheme "Ferry FYI" \
  -clonedSourcePackagesDirPath "$ios_diagnostics/SourcePackages" \
  -packageCachePath "$ios_diagnostics/PackageCache" \
  -disablePackageRepositoryCache \
  -scmProvider system \
  -onlyUsePackageVersionsFromResolvedFile
```

The command-scoped Git settings are useful when the host rewrites public HTTPS
package URLs to an unavailable SSH route. System Git and an isolated package
directory make that diagnosis reproducible. Initial resolution also downloads
binary SDK frameworks and can continue after the checkout messages stop.

Reuse those package-directory, cache, SCM, and lockfile flags for the subsequent
Simulator build and device archive. Use a separate `-derivedDataPath` for their
build products. `CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO` verifies native
compilation without signing credentials; signing, IPA export, and TestFlight
publication require their own checks and release authorization.
