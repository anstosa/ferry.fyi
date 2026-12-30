#!/usr/bin/env node

import console from "node:console";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import process from "node:process";
import { pathToFileURL } from "node:url";
import {
  createAppStoreConnectTokenProvider,
  findAppStoreApp,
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

const SCOPES = ["all", "listing", "testflight"];
const REQUIRED_PROFILES = ["iphone", "ipad", "iphone-large"];
const VERSION = /^\d+\.\d+(?:\.\d+)?$/u;
const BUILD = /^\d+(?:\.\d+){0,2}$/u;
const SHA256 = /^[a-f0-9]{64}$/u;

// recognize portable paths from the native capture handoff
const isRelativePath = (path) =>
  typeof path === "string" &&
  path
    .split("/")
    .every((part) => /^[\w.-]+$/u.test(part) && part !== "." && part !== "..");

// resolve the workflow operation before it restores a private key
export const resolveAppleMetadataOperation = ({
  versionName,
  buildNumber = "",
  scope = "listing",
  apply = false,
  createVersionIfMissing = false,
  repairProfile = false,
  updateReleaseAssets = false,
  profileEncryptionPublicKey = ""
}) => {
  // reject unrecognized input and conflicting operations
  if (!VERSION.test(versionName) || !SCOPES.includes(scope)) {
    throw new Error(
      "Provide an exact numeric Apple version and valid metadata scope"
    );
  }
  // restrict provisioning changes to explicit repair mode
  if (repairProfile) {
    // repair does not support read-only mode or release metadata inputs
    if (
      !apply ||
      !profileEncryptionPublicKey.trim() ||
      updateReleaseAssets ||
      scope !== "listing" ||
      buildNumber ||
      createVersionIfMissing
    ) {
      throw new Error(
        "Provisioning repair requires apply_changes and a public key with no release metadata inputs"
      );
    }
    return "repair";
  }
  // avoid accepting repair-only inputs or ambiguous listing selectors
  if (
    profileEncryptionPublicKey ||
    (scope !== "listing" && !updateReleaseAssets)
  ) {
    throw new Error(
      "Select release assets for TestFlight scope and use a public key only for provisioning repair"
    );
  }
  // bind beta operations to a build, and creation to a listing scope
  if (
    (scope === "listing" ? Boolean(buildNumber) : !BUILD.test(buildNumber)) ||
    (scope === "testflight" && createVersionIfMissing)
  ) {
    throw new Error(
      "Build numbers belong to TestFlight scope and version creation requires listing scope"
    );
  }
  return updateReleaseAssets ? "release-assets" : "description";
};

// validate the reviewed listing handoff before contacting apple
const loadAppleListing = async (root, versionName) => {
  const [description, whatsNew, manifest] = await Promise.all([
    textFile(resolve(root, "en-US/description.txt")),
    textFile(resolve(root, "en-US/release-notes", `${versionName}.txt`)),
    readFile(resolve(root, "screenshot-manifest.json"), "utf8").then(JSON.parse)
  ]);
  // require the known three-slot campaign and its native source
  if (
    manifest.locale !== "en-US" ||
    !/^[a-f0-9]{40}$/u.test(manifest.sourceRef ?? "") ||
    !Array.isArray(manifest.shots) ||
    !Array.isArray(manifest.requiredProfiles) ||
    manifest.requiredProfiles.length !== REQUIRED_PROFILES.length ||
    !REQUIRED_PROFILES.every((profile) =>
      manifest.requiredProfiles.includes(profile)
    ) ||
    !Array.isArray(manifest.sourceRuns) ||
    !manifest.sourceRuns.every(
      (run) =>
        isRelativePath(run) && run.startsWith("test-results/store-screenshots/")
    ) ||
    !manifest.sourceRuns.includes(manifest.sourceRun)
  ) {
    throw new Error(
      "Invalid screenshot manifest profile or native source provenance"
    );
  }
  const screenshots = [];
  const seen = new Set();
  // validate each original jpeg and its capture evidence
  for (const shot of manifest.shots) {
    const identity = `${shot.profile}/${shot.shot}`;
    const sourceRun = shot.sourceRun ?? manifest.sourceRun;
    // require actual review flags and portable native capture records
    if (
      shot.rawVisuallyReviewed !== true ||
      shot.jpegVisuallyReviewed !== true ||
      !manifest.sourceRuns.includes(sourceRun) ||
      !isRelativePath(shot.captureRecord) ||
      !shot.captureRecord.endsWith(".capture.json") ||
      !isRelativePath(shot.raw) ||
      !isRelativePath(shot.receipt) ||
      !SHA256.test(shot.rawSha256 ?? "") ||
      !SHA256.test(shot.jpegSha256 ?? "") ||
      typeof shot.capturedAt !== "string" ||
      !Number.isFinite(Date.parse(shot.capturedAt))
    ) {
      throw new Error(
        `Screenshot native capture provenance mismatch: ${identity}`
      );
    }
    // retain file reads within the metadata directory
    if (!isRelativePath(shot.file) || seen.has(identity)) {
      throw new Error(`Unsafe or duplicate screenshot: ${identity}`);
    }
    seen.add(identity);
    screenshots.push({
      profile: shot.profile,
      shot: shot.shot,
      fileName: `${shot.profile}-${shot.shot}.jpg`,
      bytes: await readFile(resolve(root, shot.file)),
      sha256: shot.jpegSha256,
      width: shot.width,
      height: shot.height
    });
  }
  const groups = validateAppStoreScreenshots(screenshots);
  // keep inherited store slots complete for the committed campaign
  if (!REQUIRED_PROFILES.every((profile) => groups[profile]?.length === 6)) {
    throw new Error(
      "Expected six screenshots in each of the three App Store profiles"
    );
  }
  return { description, whatsNew, screenshots, sourceRef: manifest.sourceRef };
};

// load only the requested store surfaces
export const loadAppleMetadata = async ({
  root = resolve("store-metadata/apple"),
  versionName,
  scope = "all"
}) => {
  // constrain version-derived file paths and requested surfaces
  if (!VERSION.test(versionName))
    throw new Error("An exact numeric Apple version is required");
  // reject unrecognized metadata scopes
  if (!SCOPES.includes(scope)) throw new Error("Invalid metadata scope");
  const [listing, whatToTest] = await Promise.all([
    scope !== "testflight" ? loadAppleListing(root, versionName) : null,
    scope !== "listing"
      ? textFile(resolve(root, "en-US/testflight", `${versionName}.txt`))
      : null
  ]);
  return { ...listing, whatToTest };
};

// retain verified text results even if screenshot processing fails
export const syncAppleListing = async ({
  bundleId,
  versionName,
  metadata,
  token,
  report,
  createVersionIfMissing = false,
  fetchImplementation = globalThis.fetch,
  screenshotSync = syncAppStoreScreenshots
}) => {
  const { appId, versionId, localizationId } = await updateAppStoreDescription({
    apply: true,
    bundleId,
    versionName,
    locale: "en-US",
    token,
    fetchImplementation,
    description: metadata.description,
    whatsNew: metadata.whatsNew,
    createVersionIfMissing
  });
  report.listing = {
    versionId,
    localizationId,
    descriptionVerified: true,
    whatsNewVerified: true
  };
  report.listing.screenshots = await screenshotSync({
    appId,
    bundleId,
    versionId,
    versionName,
    localizationId,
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

// execute the requested surfaces and retain independent outcomes
export const runAppleMetadata = async ({
  apply = false,
  buildNumber,
  bundleId,
  createVersionIfMissing = false,
  fetchImplementation = globalThis.fetch,
  metadata,
  report,
  scope = "listing",
  token,
  versionName
}) => {
  resolveAppleMetadataOperation({
    versionName,
    scope,
    buildNumber: buildNumber ?? "",
    apply,
    createVersionIfMissing,
    updateReleaseAssets: true
  });
  // isolate listing failures from the requested beta operation
  if (scope !== "testflight") {
    try {
      // read exact draft readiness and existing placements without writing
      if (!apply) {
        report.listingReadiness = await updateAppStoreDescription({
          bundleId,
          versionName,
          description: metadata.description,
          token,
          fetchImplementation,
          createVersionIfMissing
        });
        const { localizationId } = report.listingReadiness;
        // a pending version or locale has no placements to inspect
        if (localizationId) {
          report.placementInventory = await inspectAppStorePlacements({
            localizationId,
            token,
            fetchImplementation
          });
        }
      } else {
        await syncAppleListing({
          bundleId,
          versionName,
          metadata,
          token,
          report,
          fetchImplementation,
          createVersionIfMissing
        });
      }
    } catch (error) {
      report.listingError =
        error instanceof Error ? error.message : String(error);
    }
  }
  // keep beta operations independent of public listing agreements
  if (scope !== "listing") {
    // use the shared authenticated app lookup
    const request = (path) =>
      requestAppStoreConnect({ path, token, fetchImplementation });
    const { id: appId } = await findAppStoreApp(request, bundleId);
    report.testflight = await syncTestFlightMetadata({
      appId,
      apply,
      versionName,
      buildNumber,
      whatsNew: metadata.whatToTest,
      token,
      fetchImplementation
    });
    // report incomplete processing, audience or compliance checks
    if (report.testflight.blocker) {
      throw new Error(
        `TestFlight ${apply ? "distribution" : "preflight"} blocked: ${report.testflight.blocker}`
      );
    }
  }
  // surface listing failures after completing independent beta work
  if (report.listingError) throw new Error(report.listingError);
  report.completed = true;
};

// update only the confirmed version and internal test build
const main = async () => {
  const versionName = required("APP_STORE_VERSION");
  const scope = process.env.APP_STORE_METADATA_SCOPE || "all";
  const buildNumber = process.env.APP_STORE_BUILD_NUMBER?.trim() || null;
  const apply = process.env.APP_STORE_APPLY_CHANGES === "true";
  const createVersionIfMissing =
    process.env.APP_STORE_CREATE_VERSION_IF_MISSING === "true";
  resolveAppleMetadataOperation({
    versionName,
    scope,
    buildNumber: buildNumber ?? "",
    apply,
    createVersionIfMissing,
    updateReleaseAssets: true
  });
  const metadata = await loadAppleMetadata({ versionName, scope });
  const privateKey = await readFile(
    required("APP_STORE_CONNECT_PRIVATE_KEY_PATH"),
    "utf8"
  );
  const token = createAppStoreConnectTokenProvider({
    issuerId: required("APP_STORE_CONNECT_ISSUER_ID"),
    keyId: required("APP_STORE_CONNECT_API_KEY_ID"),
    privateKey
  });
  const report = {
    versionName,
    buildNumber,
    scope,
    apply,
    sourceRef: metadata.sourceRef ?? null
  };
  const reportPath = resolve(
    process.env.APP_STORE_METADATA_REPORT_PATH ||
      "test-results/apple-metadata/report.json"
  );
  await mkdir(dirname(reportPath), { recursive: true });
  // retain the public audit even on a failed update
  try {
    await runAppleMetadata({
      apply,
      buildNumber,
      bundleId: process.env.APP_STORE_BUNDLE_ID?.trim() || "fyi.ferry",
      createVersionIfMissing,
      metadata,
      report,
      scope,
      token,
      versionName
    });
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

// bind workflows to a single validated route before credentials are restored
const resolveWorkflowOperation = async () => {
  const operation = resolveAppleMetadataOperation({
    versionName: required("APP_STORE_VERSION"),
    scope: process.env.APP_STORE_METADATA_SCOPE,
    buildNumber: process.env.APP_STORE_BUILD_NUMBER?.trim(),
    apply: process.env.APP_STORE_APPLY_CHANGES === "true",
    createVersionIfMissing:
      process.env.APP_STORE_CREATE_VERSION_IF_MISSING === "true",
    repairProfile: process.env.APP_STORE_REPAIR_PROFILE === "true",
    updateReleaseAssets: process.env.APP_STORE_UPDATE_RELEASE_ASSETS === "true",
    profileEncryptionPublicKey:
      process.env.IOS_PROFILE_ENCRYPTION_PUBLIC_KEY_BASE64?.trim()
  });
  await writeFile(required("GITHUB_OUTPUT"), `operation=${operation}\n`, {
    flag: "a"
  });
};

// run only as a command line program
if (
  process.argv[1] &&
  pathToFileURL(resolve(process.argv[1])).href === import.meta.url
) {
  const run =
    process.argv[2] === "--resolve-operation" ? resolveWorkflowOperation : main;
  run().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
}
