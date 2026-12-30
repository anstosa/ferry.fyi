// @vitest-environment node

import { Buffer } from "node:buffer";
import { spawnSync } from "node:child_process";
import {
  constants,
  createDecipheriv,
  createHash,
  generateKeyPairSync,
  privateDecrypt
} from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import process from "node:process";

import { describe, expect, it, vi } from "vitest";

import {
  encryptProfileEnvelope,
  repairIosProvisioningProfile
} from "../../scripts/repair-ios-provisioning-profile.mjs";

const teamId = "TEAM123456";
const seedId = "SEED123456";
const certificateBytes = Buffer.from("fixture certificate");
const certificateHash = createHash("sha256")
  .update(certificateBytes)
  .digest("hex");
const profileContent = Buffer.from("fixture profile").toString("base64");
const expiresAt = "2030-01-01T00:00:00Z";
const now = Date.parse("2026-12-30T16:00:00Z");

const decoded = {
  uuid: "fixture-uuid",
  expiresAt,
  isStoreProfile: true,
  platforms: ["iOS"],
  teamIdentifiers: [teamId],
  teamIdentifier: teamId,
  applicationIdentifier: `${seedId}.fyi.ferry`,
  apsEnvironment: "production",
  certificateHashes: [certificateHash]
};

const bundle = {
  id: "bundle-1",
  type: "bundleIds",
  attributes: { identifier: "fyi.ferry", platform: "UNIVERSAL", seedId }
};

const certificate = {
  id: "cert-1",
  type: "certificates",
  attributes: {
    certificateType: "DISTRIBUTION",
    certificateContent: certificateBytes.toString("base64"),
    expirationDate: expiresAt
  }
};

const pushCapability = {
  type: "bundleIdCapabilities",
  id: "push-1",
  attributes: { capabilityType: "PUSH_NOTIFICATIONS" }
};

const existingProfile = {
  id: "existing-1",
  type: "profiles",
  attributes: {
    profileType: "IOS_APP_STORE",
    profileState: "ACTIVE",
    uuid: decoded.uuid,
    profileContent
  }
};

const options = {
  token: "fixture-token",
  teamId,
  now,
  originalProfileDecoded: { ...decoded, apsEnvironment: null },
  decodeProfileImplementation: () => decoded
};

// match mocked requests by endpoint instead of timing
const mockApple = ({
  listBundle = [bundle],
  certificates = [certificate],
  profiles = [existingProfile],
  pushEnabled = true,
  createdProfile = { ...existingProfile, id: "created-1" },
  denied = false
} = {}) => {
  const requests: { method: string; path: string; body: unknown }[] = [];
  let hasPush = pushEnabled;
  const fetchImplementation = vi.fn((input: string, init: RequestInit) => {
    const url = new URL(input);
    const method = init.method ?? "GET";
    requests.push({
      method,
      path: url.pathname,
      body: init.body ? JSON.parse(String(init.body)) : null
    });
    expect(url.origin).toBe("https://api.appstoreconnect.apple.com");
    expect(init.redirect).toBe("error");
    // model an agreement failure containing sensitive provider detail
    if (denied) {
      return Response.json(
        {
          errors: [{ detail: "Expired agreement fixture-private-value" }]
        },
        { status: 403 }
      );
    }
    // resolve the app on an exact identifier
    if (method === "GET" && url.pathname === "/v1/bundleIds") {
      expect(url.searchParams.get("filter[identifier]")).toBe("fyi.ferry");
      return Response.json({ data: listBundle });
    }
    // return the active distribution certificates
    if (method === "GET" && url.pathname === "/v1/certificates") {
      expect(url.searchParams.get("filter[certificateType]")).toBe(
        "DISTRIBUTION,IOS_DISTRIBUTION"
      );
      return Response.json({ data: certificates });
    }
    // reflect any confirmed capability change
    if (
      method === "GET" &&
      url.pathname === "/v1/bundleIds/bundle-1/bundleIdCapabilities"
    ) {
      // model the strict page-size handling observed during the live repair
      if (url.searchParams.has("limit")) {
        return Response.json(
          { errors: [{ detail: "Page-size parameter rejected" }] },
          { status: 400 }
        );
      }
      return Response.json({ data: hasPush ? [pushCapability] : [] });
    }
    // return profiles for the exact bundle id
    if (
      method === "GET" &&
      url.pathname === "/v1/bundleIds/bundle-1/profiles"
    ) {
      return Response.json({ data: profiles });
    }
    // confirm enabling push notifications
    if (method === "POST" && url.pathname === "/v1/bundleIdCapabilities") {
      hasPush = true;
      return Response.json({ data: pushCapability }, { status: 201 });
    }
    // return the new profile id for independent verification
    if (method === "POST" && url.pathname === "/v1/profiles") {
      return Response.json(
        { data: { type: "profiles", id: "created-1" } },
        { status: 201 }
      );
    }
    // return the issued profile bytes and provider state
    if (method === "GET" && url.pathname === "/v1/profiles/created-1") {
      return Response.json({ data: createdProfile });
    }
    throw new Error("Unexpected App Store Connect request");
  });
  // expose only state-changing requests to the assertions
  const writes = () => requests.filter(({ method }) => method !== "GET");
  return { fetchImplementation, writes };
};

describe("iOS provisioning repair", () => {
  // reuse a verified release profile with its original legacy app id prefix
  it("reuses a valid production push profile without modifying Apple", async () => {
    const api = mockApple();
    const result = await repairIosProvisioningProfile({ ...options, ...api });

    expect(api.writes()).toEqual([]);
    expect(result.profileContent).toBe(profileContent);
    expect(result.report).toMatchObject({
      profileId: "existing-1",
      certificateId: certificate.id,
      apsEnvironment: "production",
      createdProfile: false,
      enabledPushCapability: false
    });
    expect(JSON.stringify(result.report)).not.toContain(profileContent);
  });

  // add the missing capability and use the existing distribution identity
  it("enables only Push Notifications and creates a profile with the exact existing certificate", async () => {
    const api = mockApple({ profiles: [], pushEnabled: false });
    const result = await repairIosProvisioningProfile({ ...options, ...api });

    expect(api.writes()).toEqual([
      {
        method: "POST",
        path: "/v1/bundleIdCapabilities",
        body: {
          data: {
            type: "bundleIdCapabilities",
            attributes: { capabilityType: "PUSH_NOTIFICATIONS" },
            relationships: {
              bundleId: { data: { type: "bundleIds", id: bundle.id } }
            }
          }
        }
      },
      {
        method: "POST",
        path: "/v1/profiles",
        body: {
          data: {
            type: "profiles",
            attributes: {
              name: "GitHub Ferry FYI 3.8 Push 20261230160000",
              profileType: "IOS_APP_STORE"
            },
            relationships: {
              bundleId: { data: { type: "bundleIds", id: bundle.id } },
              certificates: {
                data: [{ type: "certificates", id: certificate.id }]
              }
            }
          }
        }
      }
    ]);
    expect(result.report).toMatchObject({
      profileId: "created-1",
      createdProfile: true,
      enabledPushCapability: true
    });
  });

  // require both the expected app and the existing signing certificate
  it.each([
    { certificates: [], error: "existing active iOS distribution certificate" },
    {
      listBundle: [
        {
          ...bundle,
          attributes: { ...bundle.attributes, identifier: "other.app" }
        }
      ],
      error: "exact bundle ID"
    }
  ])(
    "rejects mismatched Apple resources before changing capabilities",
    async ({ error, ...fixture }) => {
      const api = mockApple({ ...fixture, pushEnabled: false });
      await expect(
        repairIosProvisioningProfile({ ...options, ...api })
      ).rejects.toThrow(error);
      expect(api.writes()).toEqual([]);
    }
  );

  // require that the incoming signing material belongs to this team
  it("rejects an original profile for another team before requesting Apple", async () => {
    const api = mockApple();
    await expect(
      repairIosProvisioningProfile({
        ...options,
        ...api,
        originalProfileDecoded: { ...decoded, teamIdentifier: "OTHERTEAM1" }
      })
    ).rejects.toThrow("expected iOS app, team and distribution certificate");
    expect(api.fetchImplementation).not.toHaveBeenCalled();
  });

  // reject apple-issued bytes that do not match the intended release
  it.each([
    { apsEnvironment: "development" },
    { certificateHashes: ["f".repeat(64)] },
    { teamIdentifiers: ["OTHERTEAM1"] },
    { expiresAt: "2026-12-29T00:00:00Z" }
  ])(
    "rejects a created profile with incompatible signing properties",
    async (override) => {
      const api = mockApple({ profiles: [] });
      await expect(
        repairIosProvisioningProfile({
          ...options,
          ...api,
          decodeProfileImplementation: () => ({ ...decoded, ...override })
        })
      ).rejects.toThrow(
        "failed app, team, certificate or production push verification"
      );
      expect(api.writes().map(({ path }) => path)).toEqual(["/v1/profiles"]);
    }
  );

  // preserve actionable public query errors for provisioning diagnostics
  it("reports a bad read parameter without a response-body dump", async () => {
    const fetchImplementation = vi.fn(() =>
      Response.json(
        { errors: [{ detail: "sensitive-provider-test-detail" }] },
        { status: 400 }
      )
    );
    await expect(
      repairIosProvisioningProfile({ ...options, fetchImplementation })
    ).rejects.toThrow(
      /^App Store Connect GET \/v1\/bundleIds failed with HTTP 400 \(query keys: filter\[identifier\]\)$/u
    );
  });

  // keep raw provider text out of both durable and terminal diagnostics
  it("omits Apple HTTP 400 detail from the repair audit and stderr", () => {
    const sentinel = "sensitive-provider-test-detail";
    const output = mkdtempSync(join(tmpdir(), "ferry-profile-diagnostic-"));
    const { publicKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
    const { privateKey } = generateKeyPairSync("ec", {
      namedCurve: "prime256v1"
    });
    const keyPath = join(output, "fixture-key.pem");
    const shim = `
      import cp from 'node:child_process';
      import { syncBuiltinESMExports } from 'node:module';
      cp.spawnSync = (command) => ({ status: 0, stdout: command === 'openssl' ? Buffer.from('plist') : ${JSON.stringify(JSON.stringify(decoded))} });
      syncBuiltinESMExports();
      globalThis.fetch = () => Promise.resolve(Response.json({errors:[{detail:${JSON.stringify(sentinel)}}]}, {status:400}));
    `;
    try {
      writeFileSync(
        keyPath,
        privateKey.export({ type: "pkcs8", format: "pem" }),
        { mode: 0o600 }
      );
      const result = spawnSync(
        process.execPath,
        [
          "--import",
          `data:text/javascript;base64,${Buffer.from(shim).toString("base64")}`,
          "scripts/repair-ios-provisioning-profile.mjs"
        ],
        {
          encoding: "utf8",
          env: {
            ...process.env,
            APP_STORE_CONNECT_API_KEY_ID: "fixture-key-id",
            APP_STORE_CONNECT_ISSUER_ID: "fixture-issuer",
            APP_STORE_CONNECT_PRIVATE_KEY_PATH: keyPath,
            IOS_DEVELOPMENT_TEAM_ID: teamId,
            IOS_PROVISIONING_PROFILE_BASE64: profileContent,
            IOS_PROFILE_ENCRYPTION_PUBLIC_KEY_BASE64: Buffer.from(
              publicKey.export({ type: "spki", format: "pem" })
            ).toString("base64"),
            IOS_PROFILE_REPAIR_OUTPUT_PATH: join(output, "repair.json")
          }
        }
      );
      expect(result.status).toBe(1);
      const audit = readFileSync(join(output, "report.json"), "utf8");
      const expected =
        "App Store Connect GET /v1/bundleIds failed with HTTP 400 (query keys: filter[identifier])";
      expect(JSON.parse(audit)).toEqual({ error: expected });
      expect(result.stderr.trim()).toBe(expected);
      expect(audit + result.stderr + result.stdout).not.toContain(sentinel);
    } finally {
      rmSync(output, { recursive: true, force: true });
    }
  });

  // retain a safe diagnostic for denied provisioning access
  it("stops on an Apple agreement failure and omits provider details", async () => {
    const api = mockApple({ denied: true });
    await expect(
      repairIosProvisioningProfile({ ...options, ...api })
    ).rejects.toThrow(
      /^App Store Connect GET \/v1\/bundleIds failed with HTTP 403 \(Apple requires an active developer agreement\)$/
    );
    expect(api.writes()).toEqual([]);
  });
});

describe("provisioning profile transport", () => {
  // round trip the exact secret payload through the encrypted artifact
  it("wraps the profile with the operator's public key and authenticates its bytes", () => {
    const { publicKey, privateKey } = generateKeyPairSync("rsa", {
      modulusLength: 2048
    });
    const envelope = encryptProfileEnvelope(profileContent, publicKey);
    const contentKey = privateDecrypt(
      {
        key: privateKey,
        oaepHash: "sha256",
        padding: constants.RSA_PKCS1_OAEP_PADDING
      },
      Buffer.from(envelope.encryptedKey, "base64")
    );
    const decipher = createDecipheriv(
      "aes-256-gcm",
      contentKey,
      Buffer.from(envelope.iv, "base64")
    );
    decipher.setAuthTag(Buffer.from(envelope.tag, "base64"));
    const plaintext = Buffer.concat([
      decipher.update(Buffer.from(envelope.ciphertext, "base64")),
      decipher.final()
    ]).toString("utf8");
    expect(envelope).toMatchObject({
      version: 1,
      algorithm: "RSA-OAEP-256+A256GCM"
    });
    expect(plaintext).toBe(profileContent);
    expect(JSON.stringify(envelope)).not.toContain(profileContent);
  });
});
