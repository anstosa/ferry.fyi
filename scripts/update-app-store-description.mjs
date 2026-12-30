#!/usr/bin/env node

import { Buffer } from "node:buffer";
import { sign } from "node:crypto";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import process from "node:process";
import { pathToFileURL, URLSearchParams } from "node:url";

const APP_STORE_CONNECT_API_ORIGIN = "https://api.appstoreconnect.apple.com";
const APP_STORE_DESCRIPTION_LIMIT = 4000;
const TOKEN_LIFETIME_SECONDS = 19 * 60;

/** Reads one required environment variable. */
const getRequiredEnvironmentVariable = (name) => {
  const value = process.env[name]?.trim();
  // required value guard
  if (!value) {
    throw new Error(`Missing required environment variable: ${name}`);
  }
  return value;
};

/** Encodes one JSON Web Token segment. */
const encodeTokenSegment = (value) =>
  Buffer.from(JSON.stringify(value)).toString("base64url");

/** Creates one App Store Connect API token. */
export const createAppStoreConnectToken = ({
  issuerId,
  keyId,
  privateKey,
  now = Math.floor(Date.now() / 1000)
}) => {
  const header = encodeTokenSegment({ alg: "ES256", kid: keyId, typ: "JWT" });
  const payload = encodeTokenSegment({
    aud: "appstoreconnect-v1",
    exp: now + TOKEN_LIFETIME_SECONDS,
    iat: now,
    iss: issuerId
  });
  const unsignedToken = `${header}.${payload}`;
  const signature = sign("sha256", Buffer.from(unsignedToken), {
    dsaEncoding: "ieee-p1363",
    key: privateKey
  }).toString("base64url");
  return `${unsignedToken}.${signature}`;
};

// refresh authentication before expiry without retrying a write
export const createAppStoreConnectTokenProvider = ({
  issuerId,
  keyId,
  privateKey,
  now = () => Math.floor(Date.now() / 1000)
}) => {
  let token;
  let refreshAt = 0;
  // reuse a short-lived token within its safe window
  return () => {
    const issuedAt = now();
    // leave time for an in-flight api request
    if (!token || issuedAt >= refreshAt) {
      token = createAppStoreConnectToken({
        issuerId,
        keyId,
        privateKey,
        now: issuedAt
      });
      refreshAt = issuedAt + TOKEN_LIFETIME_SECONDS - 60;
    }
    return token;
  };
};

/** Reads useful App Store Connect error details. */
const getApiErrorDetails = (payload) => {
  // json api error guard
  if (!payload || !Array.isArray(payload.errors)) {
    return null;
  }
  const details = [];
  // collect provider error messages
  for (const error of payload.errors) {
    // readable detail guard
    if (typeof error?.detail === "string" && error.detail.trim()) {
      details.push(error.detail.trim());
    }
  }
  return details.length > 0 ? details.join("; ") : null;
};

/** Sends one authenticated App Store Connect request. */
export const requestAppStoreConnect = async ({
  body,
  fetchImplementation,
  method = "GET",
  path,
  token
}) => {
  const response = await fetchImplementation(
    `${APP_STORE_CONNECT_API_ORIGIN}${path}`,
    {
      body: body ? JSON.stringify(body) : undefined,
      headers: {
        Accept: "application/json",
        Authorization: `Bearer ${typeof token === "function" ? token() : token}`,
        ...(body ? { "Content-Type": "application/json" } : {})
      },
      method
    }
  );
  const responseText = await response.text();
  let payload = null;
  // response body guard
  if (responseText) {
    // parse provider response
    try {
      payload = JSON.parse(responseText);
    } catch {
      payload = null;
    }
  }
  // provider success guard
  if (!response.ok) {
    const details = getApiErrorDetails(payload);
    throw Object.assign(
      new Error(
        `App Store Connect ${method} ${path} failed with ${response.status}${
          details ? `: ${details}` : ""
        }`
      ),
      { status: response.status }
    );
  }
  return payload;
};

// accept at most one exact resource in a filtered collection
const getFilteredResource = (payload, type, matches) => {
  const resources = payload?.data;
  const resource = resources?.[0];
  // reject incomplete, ambiguous or mismatched api results
  if (
    !Array.isArray(resources) ||
    resources.length > 1 ||
    payload.links?.next ||
    (resources.length === 1 &&
      (typeof resource?.id !== "string" ||
        !resource.id ||
        resource.type !== type ||
        !matches(resource.attributes)))
  ) {
    throw new Error(`App Store Connect returned invalid or ambiguous ${type}`);
  }
  return resource ?? null;
};

// resolve the configured app by its exact bundle identifier
export const findAppStoreApp = async (request, bundleId) => {
  const query = new URLSearchParams({
    "filter[bundleId]": bundleId,
    limit: "2"
  });
  const app = getFilteredResource(
    await request(`/v1/apps?${query}`),
    "apps",
    (attributes) => attributes?.bundleId === bundleId
  );
  // require an exact app before issuing scoped requests
  if (!app) throw new Error(`No App Store Connect app found for ${bundleId}`);
  return app;
};

// verify the exact editable ios draft before touching its localization
const assertEditableDraft = (version, versionName) => {
  const attributes = version?.attributes;
  // require the current state field when apple returns both names
  if (
    typeof version?.id !== "string" ||
    !version.id ||
    version.type !== "appStoreVersions" ||
    attributes?.versionString !== versionName ||
    attributes.platform !== "IOS" ||
    (attributes.appVersionState ?? attributes.appStoreState) !==
      "PREPARE_FOR_SUBMISSION"
  ) {
    throw new Error(
      `App Store version ${versionName} is not an editable iOS draft`
    );
  }
};

// handle description preflight and apply through the same draft lookup
export const updateAppStoreDescription = async ({
  apply = false,
  bundleId,
  createVersionIfMissing = false,
  description,
  fetchImplementation = globalThis.fetch,
  locale = "en-US",
  token,
  versionName,
  whatsNew
}) => {
  // bind all authenticated requests to the app store transport
  const request = (path, method, body) =>
    requestAppStoreConnect({ path, method, body, token, fetchImplementation });
  const app = await findAppStoreApp(request, bundleId);
  const versionQuery = new URLSearchParams({
    "filter[platform]": "IOS",
    "filter[versionString]": versionName,
    limit: "2"
  });
  let version = getFilteredResource(
    await request(
      `/v1/apps/${encodeURIComponent(app.id)}/appStoreVersions?${versionQuery}`
    ),
    "appStoreVersions",
    (attributes) =>
      attributes?.platform === "IOS" && attributes.versionString === versionName
  );
  const createdVersion = !version;
  // create a manual draft only with explicit permission
  if (!version) {
    // surface the missing prerequisite in both modes
    if (!createVersionIfMissing) {
      throw new Error(
        `App Store version ${versionName} does not exist; create it or enable version creation`
      );
    }
    // report a future creation without writing anything
    if (!apply) {
      return {
        appId: app.id,
        versionId: null,
        localizationId: null,
        creationPending: true
      };
    }
    const response = await request("/v1/appStoreVersions", "POST", {
      data: {
        attributes: {
          platform: "IOS",
          releaseType: "MANUAL",
          versionString: versionName
        },
        relationships: { app: { data: { id: app.id, type: "apps" } } },
        type: "appStoreVersions"
      }
    });
    version = response?.data;
  }
  assertEditableDraft(version, versionName);

  const type = "appStoreVersionLocalizations";
  const localizationPath = `/v1/appStoreVersions/${encodeURIComponent(version.id)}/${type}?${new URLSearchParams({ "filter[locale]": locale, limit: "2" })}`;
  // keep the locale bound to the same verified version across reads
  const getLocalization = async () =>
    getFilteredResource(
      await request(localizationPath),
      type,
      (attributes) => attributes?.locale === locale
    );
  const localization = await getLocalization();
  // expose the draft and any pending localization creation in preflight
  if (!apply) {
    return {
      appId: app.id,
      versionId: version.id,
      localizationId: localization?.id ?? null,
      creationPending: false
    };
  }

  const attributes = {
    description,
    ...(whatsNew !== undefined ? { whatsNew } : {})
  };
  let localizationId = localization?.id;
  // update matching text on the verified resource only
  if (localizationId) {
    await request(
      `/v1/${type}/${encodeURIComponent(localizationId)}`,
      "PATCH",
      {
        data: { attributes, id: localizationId, type }
      }
    );
  } else {
    const response = await request(`/v1/${type}`, "POST", {
      data: {
        attributes: { ...attributes, locale },
        relationships: {
          appStoreVersion: {
            data: { id: version.id, type: "appStoreVersions" }
          }
        },
        type
      }
    });
    localizationId = response?.data?.id;
  }
  const verified = await getLocalization();
  // confirm the same localization contains the requested copy
  if (
    !localizationId ||
    verified?.id !== localizationId ||
    verified.attributes.description !== description ||
    (whatsNew !== undefined && verified.attributes.whatsNew !== whatsNew)
  ) {
    throw new Error(`Apple listing text read-back did not match ${locale}`);
  }
  return {
    appId: app.id,
    createdLocalization: !localization,
    createdVersion,
    localizationId,
    versionId: version.id
  };
};

/** Runs the metadata update from CI. */
const main = async () => {
  const bundleId = process.env.APP_STORE_BUNDLE_ID?.trim() || "fyi.ferry";
  const descriptionPath = resolve(
    process.env.APP_STORE_DESCRIPTION_PATH?.trim() ||
      "store-metadata/apple/en-US/description.txt"
  );
  const issuerId = getRequiredEnvironmentVariable(
    "APP_STORE_CONNECT_ISSUER_ID"
  );
  const keyId = getRequiredEnvironmentVariable("APP_STORE_CONNECT_API_KEY_ID");
  const locale = process.env.APP_STORE_LOCALE?.trim() || "en-US";
  const privateKeyPath = resolve(
    getRequiredEnvironmentVariable("APP_STORE_CONNECT_PRIVATE_KEY_PATH")
  );
  const versionName = getRequiredEnvironmentVariable("APP_STORE_VERSION");
  const [descriptionSource, privateKey] = await Promise.all([
    readFile(descriptionPath, "utf8"),
    readFile(privateKeyPath, "utf8")
  ]);
  const description = descriptionSource.trim();
  // description content guard
  if (!description) {
    throw new Error(`App Store description is empty: ${descriptionPath}`);
  }
  // apple description limit guard
  if ([...description].length > APP_STORE_DESCRIPTION_LIMIT) {
    throw new Error(
      `App Store description exceeds ${APP_STORE_DESCRIPTION_LIMIT} characters`
    );
  }

  const token = createAppStoreConnectTokenProvider({
    issuerId,
    keyId,
    privateKey
  });
  const apply = process.env.APP_STORE_APPLY_CHANGES === "true";
  const result = await updateAppStoreDescription({
    apply,
    bundleId,
    createVersionIfMissing:
      process.env.APP_STORE_CREATE_VERSION_IF_MISSING === "true",
    description,
    locale,
    token,
    versionName
  });
  process.stdout.write(
    `App Store description ${apply ? "update" : "preflight"} completed for ${bundleId} ${versionName} (${locale}): ${JSON.stringify(result)}\n`
  );
};

// direct execution guard
if (
  process.argv[1] &&
  pathToFileURL(resolve(process.argv[1])).href === import.meta.url
) {
  main().catch((error) => {
    // report actionable ci failure
    process.stderr.write(
      `${error instanceof Error ? error.message : String(error)}\n`
    );
    process.exitCode = 1;
  });
}
