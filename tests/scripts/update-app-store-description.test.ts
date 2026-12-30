// @vitest-environment node

import { Buffer } from "node:buffer";
import { generateKeyPairSync, verify } from "node:crypto";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";

import { describe, expect, it, vi } from "vitest";

import {
  createAppStoreConnectToken,
  updateAppStoreDescription
} from "../../scripts/update-app-store-description.mjs";

const APP = {
  id: "app-1",
  type: "apps",
  attributes: { bundleId: "fyi.ferry" }
};
const DRAFT = {
  id: "version-36",
  type: "appStoreVersions",
  attributes: {
    versionString: "3.6",
    platform: "IOS",
    appVersionState: "PREPARE_FOR_SUBMISSION"
  }
};
const LOCALIZATION = {
  id: "localization-en-us",
  type: "appStoreVersionLocalizations",
  attributes: {
    locale: "en-US",
    description: "Updated description",
    whatsNew: "Changes since 3.7"
  }
};
const SETTINGS = {
  bundleId: "fyi.ferry",
  description: LOCALIZATION.attributes.description,
  locale: "en-US",
  token: "signed-token",
  versionName: "3.6"
};

// capture requests and reject calls outside the staged scenario
const mockApple = (...payloads: unknown[]) =>
  vi.fn<(url: string, options: RequestInit) => Response>(() => {
    // keep fixture expectations strict even on retries
    if (!payloads.length) {
      throw new Error("Unexpected App Store Connect request");
    }
    return Response.json(payloads.shift());
  });

describe("App Store description automation", () => {
  // preserve required supporter disclosure
  it("keeps the canonical description complete and within Apple's limit", async () => {
    const description = (
      await readFile(
        resolve("store-metadata/apple/en-US/description.txt"),
        "utf8"
      )
    ).trim();

    expect([...description].length).toBeLessThanOrEqual(4000);
    expect(description).toContain("Ferry FYI Supporter");
    expect(description).toContain("$2.49 per month or $19.99 per year");
    expect(description).toContain("renews automatically");
    expect(description).toContain("Restore Purchases");
    expect(description).toContain("https://ferry.fyi/terms");
    expect(description).toContain(
      "https://www.apple.com/legal/internet-services/itunes/dev/stdeula/"
    );
    expect(description).toContain("https://ferry.fyi/privacy");
  });

  // create a standards-compliant api token
  it("signs App Store Connect tokens with ES256", () => {
    const { privateKey, publicKey } = generateKeyPairSync("ec", {
      namedCurve: "P-256"
    });
    const token = createAppStoreConnectToken({
      issuerId: "issuer-id",
      keyId: "key-id",
      now: 1_800_000_000,
      privateKey
    });
    const [header, payload, signature] = token.split(".");

    expect(
      JSON.parse(Buffer.from(header, "base64url").toString("utf8"))
    ).toEqual({
      alg: "ES256",
      kid: "key-id",
      typ: "JWT"
    });
    expect(
      JSON.parse(Buffer.from(payload, "base64url").toString("utf8"))
    ).toEqual({
      aud: "appstoreconnect-v1",
      exp: 1_800_001_140,
      iat: 1_800_000_000,
      iss: "issuer-id"
    });
    expect(
      verify(
        "sha256",
        Buffer.from(`${header}.${payload}`),
        { dsaEncoding: "ieee-p1363", key: publicKey },
        Buffer.from(signature, "base64url")
      )
    ).toBe(true);
  });

  // update an existing localization
  it("patches the exact localized version description and release notes", async () => {
    const fetchImplementation = mockApple(
      { data: [APP] },
      { data: [DRAFT] },
      { data: [LOCALIZATION] },
      { data: LOCALIZATION },
      { data: [LOCALIZATION] }
    );
    const result = await updateAppStoreDescription({
      ...SETTINGS,
      apply: true,
      whatsNew: LOCALIZATION.attributes.whatsNew,
      fetchImplementation
    });

    expect(result).toEqual({
      appId: APP.id,
      createdLocalization: false,
      createdVersion: false,
      localizationId: LOCALIZATION.id,
      versionId: DRAFT.id
    });
    expect(fetchImplementation).toHaveBeenCalledTimes(5);
    expect(
      decodeURIComponent(String(fetchImplementation.mock.calls[1]?.[0]))
    ).toContain("filter[versionString]=3.6");
    expect(fetchImplementation.mock.calls[3]?.[0]).toBe(
      "https://api.appstoreconnect.apple.com/v1/appStoreVersionLocalizations/localization-en-us"
    );
    expect(fetchImplementation.mock.calls[3]?.[1]).toMatchObject({
      body: JSON.stringify({
        data: {
          attributes: {
            description: "Updated description",
            whatsNew: "Changes since 3.7"
          },
          id: "localization-en-us",
          type: "appStoreVersionLocalizations"
        }
      }),
      method: "PATCH"
    });
  });

  // fail closed on a mistyped version
  it("does not create a missing version unless explicitly enabled", async () => {
    const fetchImplementation = mockApple({ data: [APP] }, { data: [] });
    await expect(
      updateAppStoreDescription({
        ...SETTINGS,
        apply: true,
        fetchImplementation,
        versionName: "3.60"
      })
    ).rejects.toThrow(
      "App Store version 3.60 does not exist; create it or enable version creation"
    );
    expect(fetchImplementation).toHaveBeenCalledTimes(2);
  });

  // create missing version metadata
  it("creates an explicitly allowed version and localization", async () => {
    const fetchImplementation = mockApple(
      { data: [APP] },
      { data: [] },
      { data: DRAFT },
      { data: [] },
      { data: LOCALIZATION },
      { data: [LOCALIZATION] }
    );
    const result = await updateAppStoreDescription({
      ...SETTINGS,
      apply: true,
      createVersionIfMissing: true,
      fetchImplementation
    });

    expect(result).toEqual({
      appId: APP.id,
      createdLocalization: true,
      createdVersion: true,
      localizationId: LOCALIZATION.id,
      versionId: DRAFT.id
    });
    expect(fetchImplementation).toHaveBeenCalledTimes(6);
    expect(fetchImplementation.mock.calls[2]?.[0]).toBe(
      "https://api.appstoreconnect.apple.com/v1/appStoreVersions"
    );
    expect(fetchImplementation.mock.calls[2]?.[1]).toMatchObject({
      method: "POST"
    });
    expect(
      JSON.parse(String(fetchImplementation.mock.calls[2]?.[1]?.body))
    ).toMatchObject({
      data: {
        attributes: {
          platform: "IOS",
          releaseType: "MANUAL",
          versionString: "3.6"
        }
      }
    });
    expect(fetchImplementation.mock.calls[4]?.[0]).toBe(
      "https://api.appstoreconnect.apple.com/v1/appStoreVersionLocalizations"
    );
    expect(fetchImplementation.mock.calls[4]?.[1]).toMatchObject({
      method: "POST"
    });
  });

  // default preflight may report pending creation without writing
  it("reports a missing draft with authorized creation as pending in preflight", async () => {
    const fetchImplementation = mockApple({ data: [APP] }, { data: [] });
    const result = await updateAppStoreDescription({
      ...SETTINGS,
      createVersionIfMissing: true,
      fetchImplementation
    });
    expect(result).toMatchObject({ versionId: null, creationPending: true });
    expect(
      fetchImplementation.mock.calls.map(([, request]) => request.method)
    ).toEqual(["GET", "GET"]);
  });

  // reject resource mismatches before changing listing text
  it.each([
    {
      label: "ambiguous app",
      responses: [{ data: [APP, { ...APP, id: "other" }] }],
      message: "ambiguous apps"
    },
    {
      label: "unrelated app",
      responses: [
        { data: [{ ...APP, attributes: { bundleId: "other.app" } }] }
      ],
      message: "ambiguous apps"
    },
    {
      label: "ambiguous version",
      responses: [
        { data: [APP] },
        { data: [DRAFT, { ...DRAFT, id: "other" }] }
      ],
      message: "ambiguous appStoreVersions"
    },
    {
      label: "wrong locale",
      responses: [
        { data: [APP] },
        { data: [DRAFT] },
        { data: [{ ...LOCALIZATION, attributes: { locale: "fr-FR" } }] }
      ],
      message: "ambiguous appStoreVersionLocalizations"
    }
  ])("rejects $label before writing", async ({ responses, message }) => {
    const fetchImplementation = mockApple(...responses);
    await expect(
      updateAppStoreDescription({
        ...SETTINGS,
        apply: true,
        fetchImplementation
      })
    ).rejects.toThrow(message);
    expect(
      fetchImplementation.mock.calls.every(
        ([, request]) => request.method === "GET"
      )
    ).toBe(true);
  });

  // use fresh editability evidence even after preflight succeeded
  it("rejects a draft that became noneditable between preflight and apply", async () => {
    const ready = {
      ...DRAFT,
      attributes: {
        ...DRAFT.attributes,
        appVersionState: "READY_FOR_DISTRIBUTION",
        appStoreState: "PREPARE_FOR_SUBMISSION"
      }
    };
    const fetchImplementation = mockApple(
      { data: [APP] },
      { data: [DRAFT] },
      { data: [LOCALIZATION] },
      { data: [APP] },
      { data: [ready] }
    );
    await expect(
      updateAppStoreDescription({ ...SETTINGS, fetchImplementation })
    ).resolves.toMatchObject({ versionId: DRAFT.id });
    await expect(
      updateAppStoreDescription({
        ...SETTINGS,
        apply: true,
        fetchImplementation
      })
    ).rejects.toThrow("not an editable iOS draft");
    expect(
      fetchImplementation.mock.calls.every(
        ([, request]) => request.method === "GET"
      )
    ).toBe(true);
  });

  // verify writes against the same locale resource identity
  it("rejects a read-back served by a different localization", async () => {
    const fetchImplementation = mockApple(
      { data: [APP] },
      { data: [DRAFT] },
      { data: [LOCALIZATION] },
      { data: LOCALIZATION },
      { data: [{ ...LOCALIZATION, id: "other" }] }
    );
    await expect(
      updateAppStoreDescription({
        ...SETTINGS,
        apply: true,
        fetchImplementation
      })
    ).rejects.toThrow("read-back did not match");
  });
});
