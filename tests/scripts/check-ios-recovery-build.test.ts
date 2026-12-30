// @vitest-environment node

import { describe, expect, it, vi } from "vitest";

import { requireUnsubmittedIosBuild } from "../../scripts/check-ios-recovery-build.mjs";

const release = { version: "3.8", build: "263641819" };
const app = {
  id: "ferry-app",
  type: "apps",
  attributes: { bundleId: "fyi.ferry" }
};
const empty = { data: [] };

// model exact apple filters independently of the build or upload state
const apple = (
  builds: unknown = empty,
  uploads: unknown = empty,
  apps = [app]
) =>
  vi.fn((path: string) => {
    const url = new URL(path, "https://api.appstoreconnect.apple.com");
    // verify the app identity before any build lookup
    if (url.pathname === "/v1/apps") {
      expect(url.searchParams.get("filter[bundleId]")).toBe("fyi.ferry");
      return Promise.resolve({ data: apps });
    }
    // match the exact ios build, including processing builds
    if (url.pathname === "/v1/builds") {
      expect(Object.fromEntries(url.searchParams)).toEqual({
        "filter[app]": app.id,
        "filter[preReleaseVersion.platform]": "IOS",
        "filter[preReleaseVersion.version]": release.version,
        "filter[version]": release.build
      });
      return Promise.resolve(builds);
    }
    // match upload records that may not yet appear in the build inventory
    expect(url.pathname).toBe(`/v1/apps/${app.id}/buildUploads`);
    expect(Object.fromEntries(url.searchParams)).toEqual({
      "filter[platform]": "IOS",
      "filter[cfBundleShortVersionString]": release.version,
      "filter[cfBundleVersion]": release.build
    });
    return Promise.resolve(uploads);
  });

describe("TestFlight recovery replay protection", () => {
  // permit the first recovery only when both apple inventories are empty
  it("accepts an unsubmitted exact build", async () => {
    const request = apple();
    await expect(
      requireUnsubmittedIosBuild({ request, ...release })
    ).resolves.toBeUndefined();
    expect(request).toHaveBeenCalledTimes(3);
  });

  // stop while an upload is still in flight or its build is still processing
  it.each([
    [{ data: [{ attributes: { processingState: "PROCESSING" } }] }, empty],
    [empty, { data: [{ attributes: { state: { state: "PROCESSING" } } }] }]
  ])("rejects an existing Apple build or upload", async (builds, uploads) => {
    await expect(
      requireUnsubmittedIosBuild({
        request: apple(builds, uploads),
        ...release
      })
    ).rejects.toThrow("Apple already has a build or upload record");
  });

  // reject responses that cannot prove absence
  it.each([
    null,
    { data: [], links: { next: "next-page" } },
    { data: [], meta: { paging: { total: 1 } } }
  ])("rejects incomplete or inconsistent Apple inventory", async (builds) => {
    await expect(
      requireUnsubmittedIosBuild({ request: apple(builds), ...release })
    ).rejects.toThrow("incomplete or ambiguous");
  });

  // stop before checking a different or noncanonical release
  it("rejects an ambiguous app or invalid version", async () => {
    const request = apple(empty, empty, [app, app]);
    await expect(
      requireUnsubmittedIosBuild({ request, ...release, version: "3.8.0" })
    ).rejects.toThrow("Exact iOS recovery version");
    expect(request).not.toHaveBeenCalled();
    await expect(
      requireUnsubmittedIosBuild({ request, ...release })
    ).rejects.toThrow("ambiguous apps");
    expect(request).toHaveBeenCalledTimes(1);
  });
});
