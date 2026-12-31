// @vitest-environment node

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cp, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { describe, expect, it, vi } from "vitest";

import {
  readPlayMetadata,
  updatePlayMetadata
} from "../../scripts/update-play-store-metadata.mjs";

const metadataDirectory = "store-metadata/google";
const version = "3.8";
const types = ["phoneScreenshots", "sevenInchScreenshots", "tenInchScreenshots"];
const listing = {
  language: "en-US",
  title: "Ferry FYI",
  shortDescription: "Washington State Ferries",
  fullDescription: "Previous description",
  video: "https://www.youtube.com/watch?v=example"
};
const release = {
  name: version,
  status: "completed",
  versionCodes: ["263640349"],
  releaseNotes: [{ language: "es-ES", text: "Notas" }]
};
const production = {
  track: "production",
  releases: [{ name: "3.7", status: "completed", versionCodes: ["262850001"] }]
};

// simulate isolated edits and their committed state
function playFixture({
  releaseName = version,
  failUpload = false,
  rejectCommit = false,
  submitForReview = false
} = {}) {
  const published = {
    listing: { ...listing },
    tracks: [production, { track: "internal", releases: [{ ...release, name: releaseName }] }],
    images: Object.fromEntries(
      // seed each store slot with an existing image
      types.map((type) => [type, [{ sha256: "old", url: "https://example.com/old.jpg" }]])
    )
  };
  let staged = structuredClone(published);
  let count = 0;
  // emulate the api resources without any live credentials or requests
  const request = vi.fn(async (method: string, path: string, data?: unknown) => {
    // snapshot the committed state when opening an edit
    if (method === "POST" && path.endsWith("/edits")) {
      staged = structuredClone(published);
      return { id: String(++count) };
    }
    // acknowledge only a policy-safe edit commit
    if (path.includes(":commit")) {
      const query = new URLSearchParams(path.split("?")[1]);
      expect(query.get("changesInReviewBehavior")).toBe("ERROR_IF_IN_REVIEW");
      expect(query.get("changesNotSentForReview")).toBe(submitForReview ? null : "true");
      // model play refusing a concurrent review
      if (rejectCommit) throw new Error("CHANGES_ALREADY_IN_REVIEW");
      Object.assign(published, staged);
      return { id: String(count) };
    }
    // serve and update only the internal track
    if (path.endsWith("/tracks")) return { tracks: staged.tracks };
    // apply the supplied internal release change
    if (path.endsWith("/tracks/internal")) {
      staged.tracks[1] = data as typeof staged.tracks[number];
      return staged.tracks[1];
    }
    // return or patch the english listing
    if (path.endsWith("/listings/en-US")) {
      // apply only the supplied description
      if (method === "PATCH") Object.assign(staged.listing, data);
      return staged.listing;
    }
    const type = path.split("/").at(-1)?.split("?")[0] ?? "";
    // isolate image operations by slot
    if (types.includes(type)) {
      // list the slot in display order
      if (method === "GET") return { images: staged.images[type] };
      // clear old images within the edit only
      if (method === "DELETE") {
        staged.images[type] = [];
        return {};
      }
      // simulate provider failure after the old images are cleared
      if (failUpload) throw new Error("Image transfer failed");
      expect(path).toContain("/upload/androidpublisher/");
      expect(path).toContain("uploadType=media");
      const image = {
        sha256: createHash("sha256").update(data as Buffer).digest("hex"),
        url: "https://example.com/new.jpg"
      };
      staged.images[type].push(image);
      return { image };
    }
    // accept validation and the discard of an open edit
    if (path.endsWith(":validate") || (method === "DELETE" && /\/edits\/\d+$/.test(path))) return {};
    throw new Error(`Unexpected request ${method} ${path}`);
  });
  return { request, published, record: vi.fn() };
}

describe("Google Play metadata update", () => {
  // verify scoped release, listing and ordered image changes after commit
  it("retains the production track and existing listing fields while updating all three slots", async () => {
    const metadata = await readPlayMetadata(metadataDirectory, version);
    const fixture = playFixture();

    const internal = await updatePlayMetadata({ ...fixture, metadata });

    expect(internal.releases).toEqual([{
      ...release,
      releaseNotes: [...release.releaseNotes, { language: "en-US", text: metadata.releaseNotes }]
    }]);
    expect(fixture.published.listing).toEqual({ ...listing, fullDescription: metadata.fullDescription });
    expect(fixture.published.tracks[0]).toEqual(production);
    // compare the stored hashes to the original ordered exports
    for (const type of types) {
      expect(fixture.published.images[type].map(({ sha256 }) => sha256)).toEqual(
        // preserve exact file order
        metadata.screenshots[type].map(({ sha256 }: { sha256: string }) => sha256)
      );
    }
    // retain preflight, staged, acknowledgement and readback evidence
    expect(fixture.record.mock.calls.map(([name]) => name)).toEqual(["before", "staged", "commit", "after"]);
  });

  // isolate listing permissions without changing any release
  it("can submit listing assets for review without writing any track", async () => {
    const metadata = await readPlayMetadata(metadataDirectory, version);
    const fixture = playFixture({ submitForReview: true });
    const originalTracks = structuredClone(fixture.published.tracks);

    await updatePlayMetadata({
      ...fixture,
      metadata,
      includeReleaseNotes: false,
      submitForReview: true
    });

    expect(fixture.published.tracks).toEqual(originalTracks);
    expect(fixture.published.listing.fullDescription).toBe(metadata.fullDescription);
    // prove that no track update was issued
    expect(fixture.request.mock.calls.some(([method, path]) => method === "PUT" && path.endsWith("/tracks/internal"))).toBe(false);
    // preserve the complete ordered set in every form factor
    for (const type of types) {
      expect(fixture.published.images[type].map(({ sha256 }) => sha256)).toEqual(
        // compare the original approved jpeg hashes
        metadata.screenshots[type].map(({ sha256 }: { sha256: string }) => sha256)
      );
    }
  });

  // refuse to change metadata if the selected build is absent
  it("does not update the listing or track when the requested release is missing", async () => {
    const metadata = await readPlayMetadata(metadataDirectory, version);
    const fixture = playFixture({ releaseName: "3.7" });

    await expect(updatePlayMetadata({ ...fixture, metadata })).rejects.toThrow("Expected exactly one existing internal release named 3.8");
    // only create, read and discard the edit
    expect(fixture.request.mock.calls.filter(([method]) => method !== "GET").map(([method]) => method)).toEqual(["POST", "DELETE"]);
  });

  // preserve the committed listing and screenshots on provider failure
  it.each([
    { failUpload: true, message: "Image transfer failed" },
    {
      rejectCommit: true,
      submitForReview: true,
      message: "CHANGES_ALREADY_IN_REVIEW"
    }
  ])("discards an unsuccessful edit with $message", async ({ message, ...options }) => {
    const metadata = await readPlayMetadata(metadataDirectory, version);
    const fixture = playFixture(options);
    const before = structuredClone(fixture.published);

    await expect(updatePlayMetadata({
      ...fixture,
      metadata,
      submitForReview: options.submitForReview
    })).rejects.toThrow(message);
    expect(fixture.published).toEqual(before);
    expect(fixture.request.mock.calls.at(-1)).toEqual(["DELETE", "/androidpublisher/v3/applications/fyi.ferry/edits/1"]);
  });

  // reject ambiguous review settings before loading credentials
  it("rejects an invalid automatic review setting at the command line", () => {
    const result = spawnSync(process.execPath, ["scripts/update-play-store-metadata.mjs"], {
      encoding: "utf8",
      env: { PLAY_VERSION: version, PLAY_SUBMIT_FOR_REVIEW: "yes" }
    });

    expect(result.status).toBe(1);
    expect(result.stderr).toContain("PLAY_SUBMIT_FOR_REVIEW must be true or false");
  });

  // detect changed jpeg bytes before authenticating
  it("rejects a screenshot whose bytes differ from its receipt", async () => {
    const directory = await mkdtemp(join(tmpdir(), "ferry-play-metadata-"));
    try {
      await cp(metadataDirectory, directory, { recursive: true });
      const image = join(directory, "en-US/images/phoneScreenshots/01-schedule.jpg");
      const data = await readFile(image);
      data[data.length - 3] ^= 1;
      await writeFile(image, data);

      await expect(readPlayMetadata(directory, version)).rejects.toThrow("Screenshot hash mismatch");
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });
});
