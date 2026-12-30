import { Buffer } from "node:buffer";
import console from "node:console";
import process from "node:process";
import { resolve } from "node:path";
import { pathToFileURL, URLSearchParams } from "node:url";

import {
  createAppStoreConnectToken,
  findAppStoreApp,
  requestAppStoreConnect
} from "./update-app-store-description.mjs";

// prove there are no existing build or upload records at apple
export const requireUnsubmittedIosBuild = async ({
  request,
  version,
  build
}) => {
  // use the canonical publication version and exact numeric build
  if (
    !/^(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)$/u.test(version) ||
    !/^[1-9][0-9]*$/u.test(build)
  ) {
    throw new Error("Exact iOS recovery version and build are required");
  }
  const app = await findAppStoreApp(request, "fyi.ferry");
  const buildQuery = new URLSearchParams({
    "filter[app]": app.id,
    "filter[preReleaseVersion.platform]": "IOS",
    "filter[preReleaseVersion.version]": version,
    "filter[version]": build
  });
  const uploadQuery = new URLSearchParams({
    "filter[platform]": "IOS",
    "filter[cfBundleShortVersionString]": version,
    "filter[cfBundleVersion]": build
  });
  const records = await Promise.all([
    request(`/v1/builds?${buildQuery}`),
    request(
      `/v1/apps/${encodeURIComponent(app.id)}/buildUploads?${uploadQuery}`
    )
  ]);
  // only complete empty collections prove absence before uploading
  if (
    records.some(
      (record) =>
        !Array.isArray(record?.data) ||
        record.links?.next ||
        (record.meta?.paging?.total != null &&
          record.meta.paging.total !== record.data.length)
    )
  ) {
    throw new Error(
      "Apple returned an incomplete or ambiguous iOS build inventory"
    );
  }
  // include processing and failed deliveries in the replay guard
  if (records.some(({ data }) => data.length > 0)) {
    throw new Error(
      "Apple already has a build or upload record for this exact iOS build"
    );
  }
};

// authenticate only apple's read-only recovery checks
const main = async () => {
  const {
    APP_STORE_CONNECT_API_KEY_BASE64: privateKeyBase64,
    APP_STORE_CONNECT_API_KEY_ID: keyId,
    APP_STORE_CONNECT_ISSUER_ID: issuerId,
    RECOVERY_VERSION: version,
    RECOVERY_BUILD_NUMBER: build
  } = process.env;
  // fail before requests when credentials are incomplete
  if (!privateKeyBase64 || !keyId || !issuerId) {
    throw new Error("App Store Connect recovery credentials are incomplete");
  }
  const token = createAppStoreConnectToken({
    issuerId,
    keyId,
    privateKey: Buffer.from(privateKeyBase64, "base64")
  });
  // suppress free-form provider details in recovery logs
  const request = async (path) => {
    try {
      return await requestAppStoreConnect({
        path,
        token,
        fetchImplementation: globalThis.fetch
      });
    } catch (error) {
      const status = Number.isInteger(error?.status)
        ? ` (HTTP ${error.status})`
        : "";
      throw new Error(
        `Could not verify the build with App Store Connect${status}`
      );
    }
  };
  await requireUnsubmittedIosBuild({ request, version, build });
  console.log(
    `App Store Connect found no build or upload records for iOS ${version} (${build})`
  );
};

// run only as a workflow entry point
if (
  process.argv[1] &&
  pathToFileURL(resolve(process.argv[1])).href === import.meta.url
) {
  main().catch((error) => {
    console.error(
      error instanceof Error
        ? error.message
        : "Could not verify the recovery build"
    );
    process.exitCode = 1;
  });
}
