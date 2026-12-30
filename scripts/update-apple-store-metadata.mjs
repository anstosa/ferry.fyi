#!/usr/bin/env node

import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";
import {
  createAppStoreConnectToken,
  requestAppStoreConnect,
  updateAppStoreDescription
} from "./update-app-store-description.mjs";
import {
  syncAppStoreScreenshots,
  inspectAppStorePlacements,
  validateAppStoreScreenshots
} from "./update-app-store-screenshots.mjs";
import { syncTestFlightMetadata } from "./update-testflight-metadata.mjs";

// require an explicit setting
const required = (name) => {
  const value = process.env[name]?.trim();
  // reject incomplete configuration
  if (!value) throw new Error(`Missing required environment variable: ${name}`);
  return value;
};

// enforce apple text limits before mutations
const textFile = async (path) => {
  const text = (await readFile(path, "utf8")).trim();
  // reject empty or oversized copy
  if (!text || [...text].length > 4000)
    throw new Error(`Text must contain 1–4000 characters: ${path}`);
  return text;
};

// validate the complete local handoff before contacting apple
export const loadAppleMetadata = async ({
  root = resolve("store-metadata/apple"),
  versionName
}) => {
  // constrain version-derived file paths
  if (!/^\d+\.\d+(?:\.\d+)?$/.test(versionName))
    throw new Error("An exact numeric Apple version is required");
  const [description, whatsNew, whatToTest, manifest] = await Promise.all([
    textFile(resolve(root, "en-US/description.txt")),
    textFile(resolve(root, "en-US/release-notes", `${versionName}.txt`)),
    textFile(resolve(root, "en-US/testflight", `${versionName}.txt`)),
    readFile(resolve(root, "screenshot-manifest.json"), "utf8").then(JSON.parse)
  ]);
  // require the reviewed english campaign
  if (manifest.locale !== "en-US" || !Array.isArray(manifest.shots))
    throw new Error("Invalid screenshot manifest");
  const screenshots = [];
  const seen = new Set();
  // validate each original jpeg and its review declaration
  for (const shot of manifest.shots) {
    const path = resolve(root, shot.file);
    const identity = `${shot.profile}/${shot.shot}`;
    // retain file reads within the metadata directory
    if (!path.startsWith(resolve(root) + sep) || seen.has(identity))
      throw new Error(`Unsafe or duplicate screenshot: ${identity}`);
    const bytes = await readFile(path);
    // require the original visual review before validating binary content
    if (!shot.rawVisuallyReviewed || !shot.jpegVisuallyReviewed) {
      throw new Error(
        `Screenshot provenance or dimensions mismatch: ${identity}`
      );
    }
    seen.add(identity);
    screenshots.push({
      profile: shot.profile,
      shot: shot.shot,
      fileName: `${shot.profile}-${shot.shot}.jpg`,
      bytes,
      sha256: shot.jpegSha256,
      width: shot.width,
      height: shot.height,
      altText: shot.altText
    });
  }
  validateAppStoreScreenshots(screenshots);
  return {
    description,
    whatsNew,
    whatToTest,
    screenshots,
    sourceRef: manifest.sourceRef
  };
};

// retain verified text results even if screenshot processing fails
export const syncAppleListing = async ({
  appId,
  bundleId,
  versionName,
  metadata,
  token,
  before,
  report,
  createVersionIfMissing = false,
  fetchImplementation = globalThis.fetch,
  screenshotSync = syncAppStoreScreenshots
}) => {
  // send authenticated requests through the shared transport
  const request = (path) =>
    requestAppStoreConnect({ path, token, fetchImplementation });
  // restrict listing updates to an editable draft
  if (
    before &&
    (before.attributes?.appVersionState ?? before.attributes?.appStoreState) !==
      "PREPARE_FOR_SUBMISSION"
  )
    throw new Error(`Version ${versionName} is not an editable draft`);
  await updateAppStoreDescription({
    bundleId,
    versionName,
    locale: "en-US",
    token,
    fetchImplementation,
    description: metadata.description,
    whatsNew: metadata.whatsNew,
    createVersionIfMissing
  });
  const after = await request(
    `/v1/apps/${appId}/appStoreVersions?${new URLSearchParams({ "filter[platform]": "IOS", "filter[versionString]": versionName, limit: "10" })}`
  );
  const version = after.data[0];
  const localizations = await request(
    `/v1/appStoreVersions/${version.id}/appStoreVersionLocalizations?${new URLSearchParams({ "filter[locale]": "en-US", limit: "10" })}`
  );
  const localization = localizations.data[0];
  // verify both text fields before placing images
  if (
    localization?.attributes?.description !== metadata.description ||
    localization?.attributes?.whatsNew !== metadata.whatsNew
  )
    throw new Error("Apple listing text read-back did not match");
  report.listing = {
    versionId: version.id,
    localizationId: localization.id,
    descriptionVerified: true,
    whatsNewVerified: true
  };
  report.listing.screenshots = await screenshotSync({
    appId,
    localizationId: localization.id,
    screenshots: metadata.screenshots,
    token,
    fetchImplementation,
    // retain a cumulative public snapshot before and after placement changes
    onProgress: (progress) => {
      report.listing.screenshotsProgress = progress;
    }
  });
  return report.listing;
};

// update only the confirmed version and internal test build
const main = async () => {
  const versionName = required("APP_STORE_VERSION");
  const scope = process.env.APP_STORE_METADATA_SCOPE || "all";
  // reject unknown surfaces
  if (!["all", "listing", "testflight"].includes(scope))
    throw new Error("Invalid metadata scope");
  const buildNumber =
    scope !== "listing" ? required("APP_STORE_BUILD_NUMBER") : null;
  // reject invalid build identifiers before any provider write
  if (buildNumber !== null && !/^\d+(?:\.\d+){0,2}$/.test(buildNumber)) {
    throw new Error("An exact numeric TestFlight build number is required");
  }
  const metadata = await loadAppleMetadata({ versionName });
  const privateKey = await readFile(
    required("APP_STORE_CONNECT_PRIVATE_KEY_PATH"),
    "utf8"
  );
  const token = createAppStoreConnectToken({
    issuerId: required("APP_STORE_CONNECT_ISSUER_ID"),
    keyId: required("APP_STORE_CONNECT_API_KEY_ID"),
    privateKey
  });
  // send authenticated json api requests
  const request = (path) =>
    requestAppStoreConnect({ path, token, fetchImplementation: fetch });
  const bundleId = process.env.APP_STORE_BUNDLE_ID?.trim() || "fyi.ferry";
  const apps = await request(
    `/v1/apps?${new URLSearchParams({ "filter[bundleId]": bundleId, limit: "2" })}`
  );
  // resolve one exact app
  if (apps?.data?.length !== 1)
    throw new Error(`Expected one app for ${bundleId}`);
  const appId = apps.data[0].id;
  let before = null;
  // keep beta operations independent of public listing agreements
  if (scope !== "testflight") {
    const versions = await request(
      `/v1/apps/${appId}/appStoreVersions?${new URLSearchParams({ "filter[platform]": "IOS", "filter[versionString]": versionName, limit: "10" })}`
    );
    // reject ambiguous versions before listing changes
    if (!Array.isArray(versions?.data) || versions.data.length > 1)
      throw new Error("Invalid version response");
    before = versions.data[0] ?? null;
  }
  const apply = process.env.APP_STORE_APPLY_CHANGES === "true";
  const report = {
    versionName,
    buildNumber,
    scope,
    apply,
    sourceRef: metadata.sourceRef,
    before
  };
  const reportPath = resolve(
    process.env.APP_STORE_METADATA_REPORT_PATH ||
      "test-results/apple-metadata/report.json"
  );
  await mkdir(dirname(reportPath), { recursive: true });
  // retain the public audit even on a failed update
  try {
    // inspect inherited slots during the read-only listing preflight
    if (!apply && scope !== "testflight" && before) {
      const localizations = await request(
        `/v1/appStoreVersions/${before.id}/appStoreVersionLocalizations?${new URLSearchParams({ "filter[locale]": "en-US" })}`
      );
      const localization = localizations.data?.[0];
      // require the exact english localization before inventorying media
      if (!localization?.id)
        throw new Error("Missing en-US listing localization");
      report.placementInventory = await inspectAppStorePlacements({
        localizationId: localization.id,
        token
      });
    }
    // isolate listing failures from the requested beta metadata update
    if (apply && scope !== "testflight") {
      try {
        await syncAppleListing({
          appId,
          bundleId,
          versionName,
          metadata,
          token,
          before,
          report,
          createVersionIfMissing:
            process.env.APP_STORE_CREATE_VERSION_IF_MISSING === "true"
        });
      } catch (error) {
        report.listingError =
          error instanceof Error ? error.message : String(error);
      }
    }
    // update the exact uploaded build without external distribution
    if (apply && scope !== "listing") {
      report.testflight = await syncTestFlightMetadata({
        appId,
        versionName,
        buildNumber,
        whatsNew: metadata.whatToTest,
        locale: "en-US",
        token: createAppStoreConnectToken({
          issuerId: required("APP_STORE_CONNECT_ISSUER_ID"),
          keyId: required("APP_STORE_CONNECT_API_KEY_ID"),
          privateKey
        })
      });
      // expose saved notes separately from actual tester access
      if (!report.testflight.distributed)
        throw new Error(
          `TestFlight distribution blocked: ${report.testflight.blocker}`
        );
    }
    // surface listing failures after completing independent beta work
    if (report.listingError) throw new Error(report.listingError);
    report.completed = true;
  } catch (error) {
    report.error = error instanceof Error ? error.message : String(error);
    throw error;
  } finally {
    await writeFile(reportPath, JSON.stringify(report, null, 2) + "\n");
  }
  console.log(
    `Apple ${versionName} metadata ${apply ? "update" : "preflight"} completed; report: ${reportPath}`
  );
};

// run only as a command line program
if (
  process.argv[1] &&
  pathToFileURL(resolve(process.argv[1])).href === import.meta.url
) {
  main().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
}
