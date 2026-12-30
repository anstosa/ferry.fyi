#!/usr/bin/env node

import { Buffer } from "node:buffer";
import { spawnSync } from "node:child_process";
import {
  constants,
  createCipheriv,
  createHash,
  createPublicKey,
  publicEncrypt,
  randomBytes
} from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import process from "node:process";
import { pathToFileURL, URL, URLSearchParams } from "node:url";

import {
  createAppStoreConnectToken,
  requestAppStoreConnect
} from "./update-app-store-description.mjs";

const APPLE_ORIGIN = "https://api.appstoreconnect.apple.com";
const BUNDLE_IDENTIFIER = "fyi.ferry";
const PROFILE_TYPE = "IOS_APP_STORE";
const PUSH_CAPABILITY = "PUSH_NOTIFICATIONS";
const CERTIFICATE_TYPES = ["DISTRIBUTION", "IOS_DISTRIBUTION"];
const PROFILE_FIELDS =
  "profileType,profileState,profileContent,uuid,expirationDate";
const SAFE_QUERY_KEYS = [
  "filter[identifier]",
  "filter[certificateType]",
  "fields[certificates]",
  "fields[profiles]"
];

const PROFILE_PLIST_READER = `
import hashlib, json, plistlib, sys
from datetime import timezone

profile = plistlib.loads(sys.stdin.buffer.read())
entitlements = profile["Entitlements"]
expiration = profile["ExpirationDate"]
if expiration.tzinfo is None:
    expiration = expiration.replace(tzinfo=timezone.utc)
print(json.dumps({
    "uuid": profile["UUID"],
    "expiresAt": expiration.isoformat(),
    "teamIdentifiers": profile["TeamIdentifier"],
    "platforms": profile["Platform"],
    "applicationIdentifier": entitlements["application-identifier"],
    "teamIdentifier": entitlements["com.apple.developer.team-identifier"],
    "apsEnvironment": entitlements.get("aps-environment"),
    "certificateHashes": [hashlib.sha256(value).hexdigest() for value in profile["DeveloperCertificates"]],
    "isStoreProfile": not (
        entitlements.get("get-task-allow") or
        "ProvisionedDevices" in profile or
        profile.get("ProvisionsAllDevices")
    )
}))
`;

// require canonical base64 and allow wrapped lines
const decodeBase64 = (value, label) => {
  const source = typeof value === "string" ? value.replace(/\s/g, "") : "";
  const bytes = Buffer.from(source, "base64");
  // reject empty or malformed data
  if (!bytes.length || bytes.toString("base64") !== source) {
    throw new Error(`Invalid base64 for ${label}`);
  }
  return bytes;
};

// inspect only the necessary signing properties in memory
const decodeIosProvisioningProfile = (profileContent) => {
  const cms = decodeBase64(profileContent, "provisioning profile");
  const extracted = spawnSync(
    "openssl",
    ["cms", "-verify", "-binary", "-inform", "DER", "-noverify", "-nosigs"],
    { input: cms, maxBuffer: 8 * 1024 * 1024, timeout: 15_000 }
  );
  // avoid surfacing cms output in errors
  if (extracted.status !== 0) {
    throw new Error("Could not extract the provisioning profile CMS payload");
  }
  const parsed = spawnSync("python3", ["-c", PROFILE_PLIST_READER], {
    input: extracted.stdout,
    encoding: "utf8",
    maxBuffer: 1024 * 1024,
    timeout: 15_000
  });
  // report only structured profile properties
  if (parsed.status !== 0) {
    throw new Error("Could not read the provisioning profile entitlements");
  }
  return JSON.parse(parsed.stdout);
};

// require an rsa transport public key of suitable strength
const readTransportKey = (key) => {
  const publicKey = key?.type === "public" ? key : createPublicKey(key);
  // validate key parameters before modifying apple resources
  if (
    publicKey.asymmetricKeyType !== "rsa" ||
    publicKey.asymmetricKeyDetails.modulusLength < 2048
  ) {
    throw new Error(
      "Profile transport requires an RSA public key of at least 2048 bits"
    );
  }
  return publicKey;
};

// encrypt the base64 profile for the operator's secret update
export const encryptProfileEnvelope = (profileContent, key) => {
  const publicKey = readTransportKey(key);
  const contentKey = randomBytes(32);
  const iv = randomBytes(12);
  const cipher = createCipheriv("aes-256-gcm", contentKey, iv);
  const ciphertext = Buffer.concat([
    cipher.update(profileContent, "utf8"),
    cipher.final()
  ]);
  const encryptedKey = publicEncrypt(
    {
      key: publicKey,
      padding: constants.RSA_PKCS1_OAEP_PADDING,
      oaepHash: "sha256"
    },
    contentKey
  );
  return {
    version: 1,
    algorithm: "RSA-OAEP-256+A256GCM",
    encryptedKey: encryptedKey.toString("base64"),
    iv: iv.toString("base64"),
    tag: cipher.getAuthTag().toString("base64"),
    ciphertext: ciphertext.toString("base64")
  };
};

// fetch every page for one apple collection
const readCollection = async (request, endpoint, params = {}) => {
  const query = new URLSearchParams(params);
  let path = query.size ? `${endpoint}?${query}` : endpoint;
  const seen = new Set();
  const records = [];
  // follow only pagination on this exact apple endpoint
  while (path) {
    // reject repeated or excessive pagination
    if (seen.has(path) || seen.size >= 100) {
      throw new Error(`Invalid pagination for ${endpoint}`);
    }
    seen.add(path);
    const response = await request(path);
    // check the response shape before using it
    if (!Array.isArray(response?.data)) {
      throw new Error(`Invalid App Store Connect collection for ${endpoint}`);
    }
    records.push(...response.data);
    const next = response.links?.next;
    // stop at the final page
    if (!next) break;
    const url = new URL(next, APPLE_ORIGIN);
    // keep credentials on apple and within the same collection
    if (url.origin !== APPLE_ORIGIN || url.pathname !== endpoint) {
      throw new Error(
        `Unexpected App Store Connect pagination for ${endpoint}`
      );
    }
    path = url.pathname + url.search;
  }
  return records;
};

// verify team and explicit app identity for app store signing
const isTargetProfile = (profile, teamId, applicationIdentifier) =>
  profile?.isStoreProfile === true &&
  profile.platforms?.includes("iOS") &&
  profile.teamIdentifiers?.length === 1 &&
  profile.teamIdentifiers[0] === teamId &&
  profile.teamIdentifier === teamId &&
  profile.applicationIdentifier === applicationIdentifier;

// refresh push signing while preserving the distribution identity
export const repairIosProvisioningProfile = async ({
  originalProfileDecoded,
  token,
  teamId,
  fetchImplementation = globalThis.fetch,
  decodeProfileImplementation = decodeIosProvisioningProfile,
  now = Date.now()
}) => {
  const [certificateHash] = originalProfileDecoded?.certificateHashes ?? [];
  const applicationIdentifier = originalProfileDecoded?.applicationIdentifier;
  // require an explicit app id and the original single certificate
  if (
    !token ||
    !teamId ||
    !isTargetProfile(originalProfileDecoded, teamId, applicationIdentifier) ||
    !/^[A-Z0-9]{10}\.fyi\.ferry$/.test(applicationIdentifier ?? "") ||
    originalProfileDecoded.certificateHashes?.length !== 1 ||
    !/^[a-f0-9]{64}$/.test(certificateHash ?? "")
  ) {
    throw new Error(
      "Existing provisioning profile does not identify the expected iOS app, team and distribution certificate"
    );
  }

  // omit provider bodies from signing errors
  const request = async (path, method = "GET", body) => {
    try {
      return await requestAppStoreConnect({
        path,
        method,
        body,
        token,
        // reject redirects before forwarding authenticated requests
        fetchImplementation: (url, options) =>
          fetchImplementation(url, { ...options, redirect: "error" })
      });
    } catch (error) {
      const status =
        Number.isInteger(error?.status) &&
        error.status >= 400 &&
        error.status <= 599
          ? error.status
          : null;
      const agreement =
        status === 403 &&
        error instanceof Error &&
        /\bagreement\b/i.test(error.message);
      const url = new URL(path, APPLE_ORIGIN);
      const endpoint = url.pathname.replace(
        /^(\/v1\/bundleIds|\/v1\/profiles)\/[^/]+/,
        "$1/{id}"
      );
      // include only known parameter names and omit their values
      const queryKeys =
        status === 400 && method === "GET"
          ? SAFE_QUERY_KEYS.filter((key) => url.searchParams.has(key))
          : [];
      const detail = agreement
        ? " (Apple requires an active developer agreement)"
        : queryKeys.length
          ? ` (query keys: ${queryKeys.join(", ")})`
          : "";
      throw new Error(
        `App Store Connect ${method} ${endpoint} failed${status ? ` with HTTP ${status}` : ""}${detail}`
      );
    }
  };

  const bundleIds = await readCollection(request, "/v1/bundleIds", {
    "filter[identifier]": BUNDLE_IDENTIFIER
  });
  const [bundle] = bundleIds;
  // require the exact app id and confirm apple's prefix when available
  if (
    bundleIds.length !== 1 ||
    bundle.type !== "bundleIds" ||
    !bundle.id ||
    bundle.attributes?.identifier !== BUNDLE_IDENTIFIER ||
    !["IOS", "UNIVERSAL"].includes(bundle.attributes.platform) ||
    (bundle.attributes.seedId &&
      applicationIdentifier !==
        `${bundle.attributes.seedId}.${BUNDLE_IDENTIFIER}`)
  ) {
    throw new Error(
      `App Store Connect did not identify the exact bundle ID ${BUNDLE_IDENTIFIER}`
    );
  }

  const bundlePath = `/v1/bundleIds/${encodeURIComponent(bundle.id)}`;
  // load the bundle's current set of capabilities
  const readCapabilities = () =>
    readCollection(request, `${bundlePath}/bundleIdCapabilities`);
  // inventory existing profiles before changing the bundle settings
  const readProfiles = () =>
    readCollection(request, `${bundlePath}/profiles`, {
      "fields[profiles]": PROFILE_FIELDS
    });
  const [certificates, capabilities, profiles] = await Promise.all([
    readCollection(request, "/v1/certificates", {
      "filter[certificateType]": CERTIFICATE_TYPES.join(","),
      "fields[certificates]":
        "certificateType,certificateContent,expirationDate,activated"
    }),
    readCapabilities(),
    readProfiles()
  ]);

  // match exactly one valid distribution certificate by der fingerprint
  const matchingCertificates = certificates.filter((certificate) => {
    const attributes = certificate.attributes;
    // skip certificates that cannot sign this release
    if (
      certificate.type !== "certificates" ||
      !certificate.id ||
      !CERTIFICATE_TYPES.includes(attributes?.certificateType) ||
      attributes.activated === false ||
      !(Date.parse(attributes.expirationDate) > now) ||
      !attributes.certificateContent
    ) {
      return false;
    }
    return (
      createHash("sha256")
        .update(
          decodeBase64(
            attributes.certificateContent,
            "distribution certificate"
          )
        )
        .digest("hex") === certificateHash
    );
  });
  // require the existing distribution identity before changing apple settings
  if (matchingCertificates.length !== 1) {
    throw new Error(
      "App Store Connect did not return the existing active iOS distribution certificate"
    );
  }
  const [certificate] = matchingCertificates;

  // look up the exact push capability by type
  const hasPushCapability = (records) =>
    records.some(
      (item) =>
        item.type === "bundleIdCapabilities" &&
        item.attributes?.capabilityType === PUSH_CAPABILITY
    );
  const enabledPushCapability = !hasPushCapability(capabilities);
  // add only push notifications when needed
  if (enabledPushCapability) {
    await request("/v1/bundleIdCapabilities", "POST", {
      data: {
        type: "bundleIdCapabilities",
        attributes: { capabilityType: PUSH_CAPABILITY },
        relationships: {
          bundleId: { data: { type: "bundleIds", id: bundle.id } }
        }
      }
    });
    // confirm the capability before generating a replacement
    if (!hasPushCapability(await readCapabilities())) {
      throw new Error(
        "Apple did not confirm Push Notifications on the iOS bundle ID"
      );
    }
  }

  // decode the candidate payload and check its full signing identity
  const verifiedProfile = (resource) => {
    const attributes = resource?.attributes;
    // reject profiles unavailable for app store distribution
    if (
      resource?.type !== "profiles" ||
      !resource.id ||
      attributes?.profileType !== PROFILE_TYPE ||
      attributes.profileState !== "ACTIVE" ||
      !attributes.profileContent
    ) {
      return null;
    }
    const decoded = decodeProfileImplementation(attributes.profileContent);
    // reject an expired or mismatched profile
    if (
      !isTargetProfile(decoded, teamId, applicationIdentifier) ||
      decoded.apsEnvironment !== "production" ||
      decoded.certificateHashes?.length !== 1 ||
      decoded.certificateHashes[0] !== certificateHash ||
      !(Date.parse(decoded.expiresAt) > now) ||
      !decoded.uuid ||
      (attributes.uuid &&
        attributes.uuid.toLowerCase() !== decoded.uuid.toLowerCase())
    ) {
      return null;
    }
    return { resource, decoded };
  };

  // reread profiles after any change that can invalidate their prior state
  const candidates = enabledPushCapability ? await readProfiles() : profiles;
  const validProfiles = candidates
    .map(verifiedProfile)
    .filter(Boolean)
    .sort(
      (a, b) =>
        Date.parse(b.decoded.expiresAt) - Date.parse(a.decoded.expiresAt)
    );
  let [replacement] = validProfiles;
  const createdProfile = !replacement;
  // create a new store profile only when no valid candidate exists
  if (!replacement) {
    const timestamp = new Date(now)
      .toISOString()
      .replace(/\D/g, "")
      .slice(0, 14);
    const created = await request("/v1/profiles", "POST", {
      data: {
        type: "profiles",
        attributes: {
          name: `GitHub Ferry FYI 3.8 Push ${timestamp}`,
          profileType: PROFILE_TYPE
        },
        relationships: {
          bundleId: { data: { type: "bundleIds", id: bundle.id } },
          certificates: { data: [{ type: "certificates", id: certificate.id }] }
        }
      }
    });
    const profileId = created?.data?.id;
    // require the issued resource id before retrieving its content
    if (!profileId)
      throw new Error("Apple did not return the created profile ID");
    const query = new URLSearchParams({ "fields[profiles]": PROFILE_FIELDS });
    const download = await request(
      `/v1/profiles/${encodeURIComponent(profileId)}?${query}`
    );
    // bind the downloaded bytes to the newly created profile
    if (download?.data?.id !== profileId) {
      throw new Error(
        "Apple returned a different profile from the one created"
      );
    }
    replacement = verifiedProfile(download.data);
    // fail before transferring a profile that cannot sign the target
    if (!replacement) {
      throw new Error(
        "The generated Apple profile failed app, team, certificate or production push verification"
      );
    }
  }

  const { resource, decoded } = replacement;
  return {
    profileContent: resource.attributes.profileContent,
    report: {
      bundleIdentifier: BUNDLE_IDENTIFIER,
      bundleId: bundle.id,
      profileId: resource.id,
      profileUuid: decoded.uuid,
      expiresAt: decoded.expiresAt,
      apsEnvironment: decoded.apsEnvironment,
      certificateId: certificate.id,
      certificateSha256: certificateHash,
      createdProfile,
      enabledPushCapability
    }
  };
};

// read one required runner setting
const required = (name) => {
  const value = process.env[name]?.trim();
  // reject incomplete workflow configuration
  if (!value) throw new Error(`Missing required environment variable: ${name}`);
  return value;
};

// restore in-memory signing inputs and emit only an encrypted profile
const main = async () => {
  const output = resolve(required("IOS_PROFILE_REPAIR_OUTPUT_PATH"));
  const reportPath = resolve(dirname(output), "report.json");
  await mkdir(dirname(output), { recursive: true, mode: 0o700 });
  let report;
  // retain a sanitized audit for success or failure
  try {
    const publicKey = readTransportKey(
      decodeBase64(
        required("IOS_PROFILE_ENCRYPTION_PUBLIC_KEY_BASE64"),
        "transport public key"
      )
    );
    const teamId = required("IOS_DEVELOPMENT_TEAM_ID");
    const token = createAppStoreConnectToken({
      issuerId: required("APP_STORE_CONNECT_ISSUER_ID"),
      keyId: required("APP_STORE_CONNECT_API_KEY_ID"),
      privateKey: await readFile(
        required("APP_STORE_CONNECT_PRIVATE_KEY_PATH"),
        "utf8"
      )
    });
    const result = await repairIosProvisioningProfile({
      originalProfileDecoded: decodeIosProvisioningProfile(
        required("IOS_PROVISIONING_PROFILE_BASE64")
      ),
      teamId,
      token
    });
    report = result.report;
    const envelope = encryptProfileEnvelope(result.profileContent, publicKey);
    await writeFile(output, JSON.stringify(envelope, null, 2) + "\n", {
      mode: 0o600,
      flag: "wx"
    });
    report.encryptedProfileWritten = true;
    console.log(
      `Verified production Push Notifications profile for ${BUNDLE_IDENTIFIER}`
    );
  } catch (error) {
    report = {
      ...report,
      error:
        error instanceof Error ? error.message : "Provisioning repair failed"
    };
    throw error;
  } finally {
    await writeFile(reportPath, JSON.stringify(report, null, 2) + "\n", {
      mode: 0o600,
      flag: "wx"
    });
  }
};

// run only when invoked as a command
if (
  process.argv[1] &&
  pathToFileURL(resolve(process.argv[1])).href === import.meta.url
) {
  // print the sanitized error without a process dump
  main().catch((error) => {
    console.error(
      error instanceof Error ? error.message : "Provisioning repair failed"
    );
    process.exitCode = 1;
  });
}
