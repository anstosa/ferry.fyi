// @vitest-environment node
import { cp, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, describe, expect, it, vi } from "vitest";

import {
  loadAppleMetadata,
  resolveAppleMetadataOperation,
  runAppleMetadata,
  syncAppleListing
} from "../../scripts/update-apple-store-metadata.mjs";

const temporaryRoots: string[] = [];
const APP = { id: "app", type: "apps", attributes: { bundleId: "fyi.ferry" } };
const VERSION = {
  id: "version",
  type: "appStoreVersions",
  attributes: {
    versionString: "3.8",
    platform: "IOS",
    appVersionState: "PREPARE_FOR_SUBMISSION"
  }
};

// stage exact provider responses and expose all operations
const mockApple = (...responses: unknown[]) =>
  vi.fn<(url: string, request: RequestInit) => Response>(() => {
    // reject unexpected network activity
    if (responses.length === 0) {
      throw new Error("Unexpected App Store Connect request");
    }
    return Response.json(responses.shift());
  });

// isolate changes from the reviewed campaign
const copyMetadata = async () => {
  const root = await mkdtemp(join(tmpdir(), "ferry-apple-metadata-"));
  temporaryRoots.push(root);
  await cp("store-metadata/apple", root, { recursive: true });
  return root;
};

// remove only this test file's fixtures
afterEach(async () => {
  await Promise.all(
    temporaryRoots.splice(0).map((root) => rm(root, { recursive: true }))
  );
});

// verify asset integrity before remote updates
describe("Apple metadata preflight", () => {
  // accept the complete reviewed campaign
  it("loads six original JPEGs per form factor with the release copy", async () => {
    const metadata = await loadAppleMetadata({ versionName: "3.8" });
    expect(metadata.screenshots).toHaveLength(18);
    expect(metadata.sourceRef).toBe("da37704bfd974996b24a6c6971fef98ea4b243ac");
    expect(
      metadata.screenshots.filter((shot) => shot.profile === "iphone")
    ).toHaveLength(6);
    expect(
      metadata.screenshots.filter((shot) => shot.profile === "ipad")
    ).toHaveLength(6);
    expect(
      metadata.screenshots.filter((shot) => shot.profile === "iphone-large")
    ).toHaveLength(6);
    expect(metadata.description).toContain("Restore Purchases");
  });

  // reject changed bytes before upload
  it("rejects a JPEG changed after review", async () => {
    const root = await copyMetadata();
    const path = join(root, "en-US/screenshots/iphone/01-schedule.jpg");
    const bytes = await readFile(path);
    bytes[bytes.length - 10] ^= 1;
    await writeFile(path, bytes);
    await expect(
      loadAppleMetadata({ root, versionName: "3.8" })
    ).rejects.toThrow("invalid or duplicate filename, scene, or SHA-256");
  });

  // require actual tablet coverage
  it("rejects a phone-only handoff", async () => {
    const root = await copyMetadata();
    const path = join(root, "screenshot-manifest.json");
    const manifest = JSON.parse(await readFile(path, "utf8"));
    manifest.shots = manifest.shots.filter((shot) => shot.profile === "iphone");
    await writeFile(path, JSON.stringify(manifest));
    await expect(
      loadAppleMetadata({ root, versionName: "3.8" })
    ).rejects.toThrow("six iPhone and six iPad");
  });

  // guard the third inherited store slot as well as native evidence
  it.each([
    { key: "rawSha256", value: "bad" },
    { key: "capturedAt", value: null },
    { key: "captureRecord", value: "/tmp/alternate.capture.json" },
    { key: "rawVisuallyReviewed", value: "true" },
    { key: "sourceRun", value: "test-results/store-screenshots/different-run" }
  ])(
    "rejects invalid $key in the native capture record",
    async ({ key, value }) => {
      const root = await copyMetadata();
      const path = join(root, "screenshot-manifest.json");
      const manifest = JSON.parse(await readFile(path, "utf8"));
      manifest.shots[0][key] = value;
      await writeFile(path, JSON.stringify(manifest));
      await expect(
        loadAppleMetadata({ root, versionName: "3.8", scope: "listing" })
      ).rejects.toThrow("native capture provenance mismatch");
    }
  );

  // preserve the exact source ref for the checked-in campaign
  it("rejects an invalid native source ref", async () => {
    const root = await copyMetadata();
    const path = join(root, "screenshot-manifest.json");
    const manifest = JSON.parse(await readFile(path, "utf8"));
    manifest.sourceRef = "unverified-branch";
    await writeFile(path, JSON.stringify(manifest));
    await expect(
      loadAppleMetadata({ root, versionName: "3.8", scope: "listing" })
    ).rejects.toThrow("native source provenance");
  });

  // require all three store slots for the committed campaign
  it("rejects a campaign missing the inherited large iPhone profile", async () => {
    const root = await copyMetadata();
    const path = join(root, "screenshot-manifest.json");
    const manifest = JSON.parse(await readFile(path, "utf8"));
    manifest.shots = manifest.shots.filter(
      (shot) => shot.profile !== "iphone-large"
    );
    await writeFile(path, JSON.stringify(manifest));
    await expect(
      loadAppleMetadata({ root, versionName: "3.8", scope: "listing" })
    ).rejects.toThrow("three App Store profiles");
  });

  // keep listing and beta inputs independent
  it.each(["testflight", "listing"])(
    "loads %s with the other surface absent",
    async (scope) => {
      const root = await copyMetadata();
      // remove the irrelevant metadata inputs for this invocation
      const other =
        scope === "listing"
          ? ["en-US/testflight"]
          : [
              "en-US/description.txt",
              "en-US/release-notes",
              "screenshot-manifest.json"
            ];
      await Promise.all(
        other.map((file) => rm(join(root, file), { recursive: true }))
      );
      const result = await loadAppleMetadata({
        root,
        versionName: "3.8",
        scope
      });
      // assert the relevant payload remains usable
      if (scope === "listing") {
        expect(result.screenshots).toHaveLength(18);
      } else {
        expect(result.whatToTest).toBeTruthy();
        expect(result.screenshots).toBeUndefined();
      }
    }
  );

  // fail closed on unsafe release paths
  it("rejects unsafe versions", async () => {
    await expect(loadAppleMetadata({ versionName: "../3.8" })).rejects.toThrow(
      "exact numeric Apple version"
    );
  });
});

// exercise provider state and partial-success audit behavior
describe("Apple listing orchestration", () => {
  // retain confirmed text when a later asset upload fails
  it("accepts the current draft-state field and records verified text before images", async () => {
    const metadata = await loadAppleMetadata({ versionName: "3.8" });
    const localization = {
      id: "locale",
      type: "appStoreVersionLocalizations",
      attributes: {
        locale: "en-US",
        description: metadata.description,
        whatsNew: metadata.whatsNew
      }
    };
    const fetchImplementation = mockApple(
      { data: [APP] },
      { data: [VERSION] },
      { data: [localization] },
      { data: localization },
      { data: [localization] }
    );
    const report = {};
    // simulate a processing failure after text verification
    const screenshotSync = vi.fn(() =>
      Promise.reject(new Error("image processing failed"))
    );
    await expect(
      syncAppleListing({
        bundleId: "fyi.ferry",
        versionName: "3.8",
        metadata,
        token: "token",
        report,
        fetchImplementation,
        screenshotSync
      })
    ).rejects.toThrow("image processing failed");
    expect(report).toMatchObject({
      listing: {
        versionId: "version",
        localizationId: "locale",
        descriptionVerified: true,
        whatsNewVerified: true
      }
    });
    expect(screenshotSync).toHaveBeenCalledOnce();
    expect(screenshotSync).toHaveBeenCalledWith(
      expect.objectContaining({
        appId: APP.id,
        bundleId: "fyi.ferry",
        versionId: VERSION.id,
        versionName: "3.8",
        localizationId: "locale"
      })
    );
    expect(fetchImplementation).toHaveBeenCalledTimes(5);
  });

  // inventory an inherited placement without touching release text or beta
  it("inspects exact listing draft placement readiness using only GET", async () => {
    const localization = {
      id: "locale",
      type: "appStoreVersionLocalizations",
      attributes: { locale: "en-US" }
    };
    const fetchImplementation = mockApple(
      { data: [APP] },
      { data: [VERSION] },
      { data: [localization] },
      { data: [] }
    );
    const report = {};
    await runAppleMetadata({
      apply: false,
      bundleId: "fyi.ferry",
      fetchImplementation,
      metadata: { description: "description" },
      report,
      scope: "listing",
      token: "token",
      versionName: "3.8"
    });
    expect(report).toMatchObject({
      completed: true,
      listingReadiness: {
        versionId: "version",
        localizationId: "locale",
        creationPending: false
      },
      placementInventory: []
    });
    expect(
      fetchImplementation.mock.calls.map(([, request]) => request.method)
    ).toEqual(["GET", "GET", "GET", "GET"]);
  });

  // report missing or noneditable drafts before any write
  it.each([
    { label: "missing", versions: [], error: "does not exist" },
    {
      label: "approved",
      versions: [
        {
          ...VERSION,
          attributes: {
            ...VERSION.attributes,
            appVersionState: "READY_FOR_DISTRIBUTION"
          }
        }
      ],
      error: "not an editable iOS draft"
    }
  ])(
    "reports a $label draft as a preflight blocker",
    async ({ versions, error }) => {
      const fetchImplementation = mockApple(
        { data: [APP] },
        { data: versions }
      );
      const report = {};
      await expect(
        runAppleMetadata({
          bundleId: "fyi.ferry",
          fetchImplementation,
          metadata: { description: "description" },
          report,
          scope: "listing",
          token: "token",
          versionName: "3.8"
        })
      ).rejects.toThrow(error);
      expect(report).toMatchObject({
        listingError: expect.stringContaining(error)
      });
      expect(
        fetchImplementation.mock.calls.map(([, request]) => request.method)
      ).toEqual(["GET", "GET"]);
    }
  );

  // read beta availability independently of listing draft access
  it("checks a missing exact TestFlight build in read-only mode", async () => {
    const report = {};
    const fetchImplementation = mockApple({ data: [APP] }, { data: [] });
    await expect(
      runAppleMetadata({
        buildNumber: "263641819",
        bundleId: "fyi.ferry",
        fetchImplementation,
        metadata: { whatToTest: "Check the updated schedule." },
        report,
        scope: "testflight",
        token: "token",
        versionName: "3.8"
      })
    ).rejects.toThrow("BUILD_NOT_FOUND");
    expect(report).toMatchObject({
      testflight: { buildNumber: "263641819", blocker: "BUILD_NOT_FOUND" }
    });
    expect(
      fetchImplementation.mock.calls.map(([url, request]) => [
        new URL(url).pathname,
        request.method
      ])
    ).toEqual([
      ["/v1/apps", "GET"],
      ["/v1/builds", "GET"]
    ]);
  });
});

// cover all workflow choices before credentials are restored
describe("Apple metadata dispatch", () => {
  // keep the existing dispatch modes with explicit apply selection
  it.each([
    [{}, "description"],
    [{ apply: true }, "description"],
    [{ updateReleaseAssets: true }, "release-assets"],
    [
      {
        scope: "testflight",
        buildNumber: "263641819",
        updateReleaseAssets: true
      },
      "release-assets"
    ],
    [
      {
        scope: "all",
        buildNumber: "263641819",
        apply: true,
        updateReleaseAssets: true,
        createVersionIfMissing: true
      },
      "release-assets"
    ],
    [
      {
        apply: true,
        repairProfile: true,
        profileEncryptionPublicKey: "public-key"
      },
      "repair"
    ]
  ] as const)("routes %j to %s", (inputs, operation) => {
    expect(
      resolveAppleMetadataOperation({ versionName: "3.8", ...inputs })
    ).toBe(operation);
  });

  // reject contradictory and incomplete selectors before any apple operation
  it.each([
    { scope: "testflight", buildNumber: "263641819", apply: true },
    { repairProfile: true, profileEncryptionPublicKey: "public-key" },
    { repairProfile: true, apply: true },
    {
      repairProfile: true,
      apply: true,
      profileEncryptionPublicKey: "public-key",
      updateReleaseAssets: true
    },
    { profileEncryptionPublicKey: "public-key" },
    { scope: "testflight", updateReleaseAssets: true },
    { scope: "listing", buildNumber: "263641819", updateReleaseAssets: true },
    {
      scope: "testflight",
      buildNumber: "263641819",
      updateReleaseAssets: true,
      createVersionIfMissing: true
    }
  ])("rejects invalid options %j", (inputs) => {
    expect(() =>
      resolveAppleMetadataOperation({ versionName: "3.8", ...inputs })
    ).toThrow();
  });
});
