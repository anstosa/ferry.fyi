// @vitest-environment node
import { cp, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, describe, expect, it, vi } from "vitest";

import {
  loadAppleMetadata,
  syncAppleListing
} from "../../scripts/update-apple-store-metadata.mjs";

const temporaryRoots: string[] = [];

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
    expect([12, 18]).toContain(metadata.screenshots.length);
    expect(metadata.sourceRef).toBe("da37704bfd974996b24a6c6971fef98ea4b243ac");
    expect(
      metadata.screenshots.filter((shot) => shot.profile === "iphone")
    ).toHaveLength(6);
    expect(
      metadata.screenshots.filter((shot) => shot.profile === "ipad")
    ).toHaveLength(6);
    expect([0, 6]).toContain(
      metadata.screenshots.filter((shot) => shot.profile === "iphone-large")
        .length
    );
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
      attributes: {
        description: metadata.description,
        whatsNew: metadata.whatsNew
      }
    };
    const responses = [
      { data: [{ id: "app" }] },
      { data: [{ id: "version" }] },
      { data: [localization] },
      { data: localization },
      { data: [{ id: "version" }] },
      { data: [localization] }
    ];
    // return the exact version and localization lookup sequence
    const fetchImplementation = vi.fn(() =>
      Promise.resolve(new Response(JSON.stringify(responses.shift())))
    );
    const report = {};
    // simulate a processing failure after text verification
    const screenshotSync = vi.fn(() =>
      Promise.reject(new Error("image processing failed"))
    );
    await expect(
      syncAppleListing({
        appId: "app",
        bundleId: "fyi.ferry",
        versionName: "3.8",
        metadata,
        token: "token",
        before: { attributes: { appVersionState: "PREPARE_FOR_SUBMISSION" } },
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
    expect(fetchImplementation).toHaveBeenCalledTimes(6);
  });

  // reject an approved listing before any provider mutation
  it("does not modify a version outside the editable draft state", async () => {
    const fetchImplementation = vi.fn();
    await expect(
      syncAppleListing({
        appId: "app",
        bundleId: "fyi.ferry",
        versionName: "3.8",
        metadata: {},
        token: "token",
        before: {
          attributes: {
            appVersionState: "READY_FOR_DISTRIBUTION",
            appStoreState: "PREPARE_FOR_SUBMISSION"
          }
        },
        report: {},
        fetchImplementation
      })
    ).rejects.toThrow("not an editable draft");
    expect(fetchImplementation).not.toHaveBeenCalled();
  });
});
