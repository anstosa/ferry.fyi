// @vitest-environment node
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { runInNewContext } from "node:vm";

import sharp from "sharp";
import { describe, expect, it, vi } from "vitest";

import {
  playErrorDetail,
  readBanner,
  updateAppleBanner,
  updatePlayBanner
} from "../../scripts/update-store-banner.mjs";

const graphic = {
  sha256: "a".repeat(64),
  bytes: Buffer.from("fixture"),
  width: 5244,
  height: 2950
};
const types = ["PRODUCT_PAGE_HEADER_ASSET", "APP_STORE_SEARCH_RESULTS_ASSET"];

// isolate play snapshots until commit
function play(changed = "") {
  let counter = 0;
  let active = "b".repeat(64);
  let stored = active;
  // emulate provider reads inside the edit
  return vi.fn((method: string, path: string) => {
    // open a new snapshot
    if (path.endsWith("/edits")) {
      active = stored;
      return { id: String(++counter) };
    }
    // return all listing metadata
    if (path.endsWith("/listings")) {
      return {
        listings: [
          { language: "en-US", title: "Ferry FYI" },
          { language: "fr-FR", title: "Ferry FYI" }
        ]
      };
    }
    // return stable track data
    if (path.endsWith("/tracks")) {
      return { tracks: [{ track: "production", releases: [] }] };
    }
    // stage the requested graphic
    if (path.includes("/en-US/featureGraphic")) {
      // report the staged image hash
      if (method === "GET") {
        return { images: [{ sha256: active }] };
      }
      active = method === "DELETE" ? "" : graphic.sha256;
      return {};
    }
    // inject unrelated drift when requested
    if (path.includes("/listings/")) {
      return {
        images: [
          {
            sha256:
              active === graphic.sha256 && path.endsWith(changed) && changed
                ? "unexpected"
                : "existing"
          }
        ]
      };
    }
    // accept only the protected commit
    if (
      path.endsWith(
        ":commit?changesNotSentForReview=true&changesInReviewBehavior=ERROR_IF_IN_REVIEW"
      )
    ) {
      stored = active;
      return {};
    }
    // accept validation or edit cleanup
    if (path.endsWith(":validate") || method === "DELETE") {
      return {};
    }
    throw new Error("Unexpected Play write");
  });
}

// expose one processed universal image for both apple placement groups
function apple(occupied = false, details = false, upload = false) {
  const placements = new Map<string, string>();
  // preserve a preexisting asset when the second well is occupied
  if (occupied) {
    placements.set(types[1], "old-image");
  }
  const specId = "universal";
  let pending = upload;
  const attributes = {
    features: [
      {
        featureId: "APP_STORE_VERSIONS",
        placementPolicies: types.map((placementType) => ({
          placementType,
          groupLimits: [{ groupIds: ["ios"], maxCount: 1 }]
        }))
      }
    ],
    placementTypes: types.map((placementTypeId) => ({
      placementTypeId,
      acceptsAssetCategories: ["CREATIVE_ASSETS"],
      specMappings: [{ placementGroupId: "ios", specs: [specId] }]
    })),
    imageSpecs: [
      {
        specId,
        universalAsset: true,
        dimensions: {
          minWidth: 5244,
          maxWidth: 5244,
          minHeight: 2950,
          maxHeight: 2950
        },
        fileExtensions: ["png"],
        maxFileSize: 50_000_000
      }
    ]
  };
  // exercise the real shared app and exact version lookup
  const transfer = vi.fn((url: string, options: RequestInit) => {
    const { pathname, searchParams } = new URL(url);
    // accept only the exact signed range without api credentials
    if (pathname === "/signed") {
      expect(options.method).toBe("PUT");
      expect(options.headers).toEqual({ "Content-Type": "image/png" });
      expect(options.body).toEqual(graphic.bytes);
      return new Response(null, { status: 200 });
    }
    // exact app lookup
    if (pathname === "/v1/apps") {
      return Response.json({
        data: [
          { type: "apps", id: "app", attributes: { bundleId: "fyi.ferry" } }
        ]
      });
    }
    // current editable version
    if (pathname.endsWith("/appStoreVersions")) {
      return Response.json({
        data: [
          {
            type: "appStoreVersions",
            id: "draft",
            attributes: {
              platform: "IOS",
              versionString: "3.8",
              appVersionState: "PREPARE_FOR_SUBMISSION"
            }
          }
        ]
      });
    }
    // existing english draft
    if (pathname.endsWith("/appStoreVersionLocalizations")) {
      return Response.json({
        data: [
          {
            type: "appStoreVersionLocalizations",
            id: "english",
            attributes: { locale: "en-US" }
          }
        ]
      });
    }
    // app specific library
    if (pathname.endsWith("/assetLibrary")) {
      return Response.json({ data: { id: "library" } });
    }
    // authenticated apple placement metadata
    if (pathname.endsWith("/appAssetLibraryRefData")) {
      return Response.json({ data: [{ attributes }] });
    }
    // return the previously processed universal image
    if (
      pathname === "/v1/appAssetLibraries/library/images" ||
      pathname === "/v1/appAssetLibraryImages/new-image" ||
      pathname === "/v1/appAssetLibraryImages"
    ) {
      // report no existing reservation on first upload
      if (pathname.endsWith("/images") && pending) {
        return Response.json({ data: [] });
      }
      // acknowledge the upload after the signed operation
      if (options.method === "PATCH") {
        expect(JSON.parse(String(options.body)).data.attributes).toEqual({
          uploaded: true
        });
        pending = false;
      }
      const data = {
        id: "new-image",
        attributes: {
          referenceName: `ferry-fyi-banner-${graphic.sha256}`,
          category: "CREATIVE_ASSETS",
          fileSize: graphic.bytes.length,
          specId,
          state: "PREPARE_FOR_SUBMISSION",
          imageAsset: { width: 5244, height: 2950 }
        }
      };
      // supply a one-part signed upload
      if (pending) {
        Object.assign(data.attributes, {
          state: "AWAITING_UPLOAD",
          uploadOperations: [
            {
              url: "https://upload.example/signed",
              method: "PUT",
              requestHeaders: [{ name: "Content-Type", value: "image/png" }],
              offset: 0,
              length: graphic.bytes.length
            }
          ]
        });
      }
      return Response.json({
        data: pathname.endsWith("/images") ? [data] : data
      });
    }
    // read only requested groups
    if (pathname === "/v1/appStoreVersionLocalizations/english/placements") {
      const type = searchParams.get("filter[placementType]")!;
      const id = placements.get(type);
      return Response.json({
        data: id
          ? [
              {
                id: type,
                attributes: {
                  placementType: type,
                  placementGroup: "ios",
                  state: details ? "ACTIVE" : "PARENT_PREPARE_FOR_SUBMISSION",
                  stateDetails: details ? [{ code: "FAILED" }] : []
                },
                relationships: { image: { data: { id } } }
              }
            ]
          : []
      });
    }
    // accept targeted placement writes only
    if (
      pathname === "/v1/appAssetLibraryPlacements" &&
      options.method === "POST"
    ) {
      const { data } = JSON.parse(String(options.body));
      expect(data.relationships.appStoreVersionLocalization.data.id).toBe(
        "english"
      );
      expect(types).toContain(data.attributes.placementType);
      placements.set(
        data.attributes.placementType,
        data.relationships.image.data.id
      );
      return Response.json({ data: { id: data.attributes.placementType } });
    }
    throw new Error("Unexpected Apple request");
  });
  return { transfer, placements };
}

describe("store banner upload", () => {
  // preserve the provider's actionable reason while excluding sensitive fields
  it("limits Google Play failures to safe error fields", () => {
    const error = {
      status: "PERMISSION_DENIED",
      message: "The caller does not have permission to validate this edit.",
      details: [
        {
          reason: "PERMISSION_DENIED_FOR_RESOURCE",
          metadata: { authorization: "Bearer private-header" }
        }
      ],
      request: { body: "private-body" },
      headers: { authorization: "Bearer private-header" }
    };
    expect(playErrorDetail({ error })).toBe(
      ": PERMISSION_DENIED / PERMISSION_DENIED_FOR_RESOURCE / The caller does not have permission to validate this edit."
    );
    // suppress echoed headers even in the message field
    for (const message of [
      "Authorization: Bearer sensitive",
      "https://provider.example/upload?token=private",
      "Denied\nX-Custom-Header: sensitive",
      '{"private_key":"sensitive"}'
    ]) {
      expect(playErrorDetail({ error: { ...error, message } })).toBe(
        ": PERMISSION_DENIED / PERMISSION_DENIED_FOR_RESOURCE"
      );
    }
    expect(playErrorDetail(null)).toBe("");
  });

  // preflight the actual codec, opacity, size and binary digest
  it("accepts the Play export and rejects an Apple alpha channel", async () => {
    const root = await mkdtemp(join(tmpdir(), "store-banner-"));
    const google = join(
      root,
      "store-metadata/google/en-US/images/featureGraphic.jpg"
    );
    const applePath = join(
      root,
      "store-metadata/apple/en-US/creative-assets/banner.png"
    );
    try {
      await mkdir(dirname(google), { recursive: true });
      await mkdir(dirname(applePath), { recursive: true });
      const bytes = await sharp({
        create: {
          width: 1024,
          height: 500,
          channels: 3,
          background: "#116644"
        }
      })
        .jpeg()
        .toBuffer();
      await writeFile(google, bytes);
      expect((await readBanner("google-play", root)).sha256).toBe(
        createHash("sha256").update(bytes).digest("hex")
      );
      await sharp({
        create: {
          width: 5244,
          height: 2950,
          channels: 4,
          background: "#116644"
        }
      })
        .png()
        .toFile(applePath);
      await expect(readBanner("apple", root)).rejects.toThrow("opaque");
    } finally {
      // remove only the temporary fixtures
      await rm(root, { recursive: true, force: true });
    }
  });

  // verify fresh readback and the exact localized edit path
  it("commits one graphic and leaves listing copy and release tracks alone", async () => {
    const request = play();
    const report = {};
    await updatePlayBanner({ request, image: graphic, report });
    expect(report).toMatchObject({
      status: "verified",
      after: [graphic.sha256]
    });
    expect(
      request.mock.calls
        .filter(([method]) => method !== "GET")
        .map(([method, path]) => [method, path.split("/edits").at(-1)])
    ).toEqual([
      ["POST", ""],
      ["DELETE", "/1/listings/en-US/featureGraphic"],
      ["POST", "/1/listings/en-US/featureGraphic?uploadType=media"],
      ["POST", "/1:validate"],
      [
        "POST",
        "/1:commit?changesNotSentForReview=true&changesInReviewBehavior=ERROR_IF_IN_REVIEW"
      ],
      ["POST", ""],
      ["DELETE", "/2"]
    ]);
  });

  // discard staged updates on any scope mismatch
  it.each(["fr-FR/featureGraphic", "en-US/phoneScreenshots"])(
    "discards the edit on drift in %s",
    async (slot) => {
      const request = play(slot);
      await expect(
        updatePlayBanner({ request, image: graphic, report: {} })
      ).rejects.toThrow("changed");
      expect(request.mock.calls.at(-1)).toEqual([
        "DELETE",
        "/androidpublisher/v3/applications/fyi.ferry/edits/1"
      ]);
    }
  );

  // prove inspection makes no write or inferred version selection
  it("returns a read-only iOS inventory without choosing a version", async () => {
    const { transfer } = apple();
    const report = {};
    await updateAppleBanner({
      image: graphic,
      report,
      transfer,
      token: "fixture",
      inspect: true
    });
    expect(report).toMatchObject({
      status: "inspected",
      versions: [
        { id: "draft", version: "3.8", state: "PREPARE_FOR_SUBMISSION" }
      ]
    });
    expect(
      transfer.mock.calls.every(([, options]) => options.method === "GET")
    ).toBe(true);
  });

  // verify an isolated library upload without a selected draft
  it("uploads one signed part and leaves both placements pending without a version", async () => {
    const { transfer } = apple(false, false, true);
    const report = {};
    await updateAppleBanner({
      image: graphic,
      report,
      transfer,
      token: "fixture"
    });
    expect(report).toMatchObject({
      status: "library-verified",
      placements: Object.fromEntries(
        types.map((t) => [t, "pending version selection"])
      )
    });
    expect(
      transfer.mock.calls
        .filter(([, options]) => options.method !== "GET")
        .map(([, options]) => options.method)
    ).toEqual(["POST", "PUT", "PATCH"]);
  });

  // exercise both equivalent placement wells and recheck on a retry
  it("links both placements idempotently in an existing en-US draft", async () => {
    const { transfer, placements } = apple();
    const settings = {
      image: graphic,
      report: {},
      transfer,
      token: "fixture",
      versionName: "3.8"
    };
    await updateAppleBanner(settings);
    await updateAppleBanner(settings);
    expect(settings.report).toMatchObject({ status: "draft-verified" });
    expect(Object.fromEntries(placements)).toEqual(
      Object.fromEntries(types.map((t) => [t, "new-image"]))
    );
    expect(
      transfer.mock.calls
        .filter(([, options]) => options.method !== "GET")
        .map(([url]) => new URL(url).pathname)
    ).toEqual([
      "/v1/appAssetLibraryPlacements",
      "/v1/appAssetLibraryPlacements"
    ]);
  });

  // prevent removing an occupied slot even if the other well is empty
  it("stops before either placement write when search has different artwork", async () => {
    const { transfer } = apple(true);
    await expect(
      updateAppleBanner({
        image: graphic,
        report: {},
        transfer,
        token: "fixture",
        versionName: "3.8"
      })
    ).rejects.toThrow("Occupied");
    expect(
      transfer.mock.calls.every(([, options]) => options.method === "GET")
    ).toBe(true);
  });

  // reject apparent readiness with provider errors
  it("reports processing problems even when Apple returns ACTIVE", async () => {
    const { transfer } = apple(false, true);
    await expect(
      updateAppleBanner({
        image: graphic,
        report: {},
        transfer,
        token: "fixture",
        versionName: "3.8"
      })
    ).rejects.toThrow("not ready");
  });
});

// evaluate the actual workflow job conditions
it("routes banner-only dispatches exclusively to the isolated job", () => {
  const workflow = readFileSync(
    ".github/workflows/update-app-store-description.yml",
    "utf8"
  );
  const jobs = workflow.split(/^ {2}[\w-]+:\n/m).slice(-3);
  // evaluate each real guard
  const select = (inputs: Record<string, unknown>) =>
    jobs.map((job) =>
      Boolean(runInNewContext(/^ {4}if: (.*)$/m.exec(job)![1], { inputs }))
    );
  // verify both platforms and current defaults
  for (const platform of ["apple", "google-play"]) {
    expect(select({ platform, banner_only: true })).toEqual([
      true,
      false,
      false
    ]);
    expect(select({ platform, banner_only: false })).toEqual([
      false,
      platform === "apple",
      platform === "google-play"
    ]);
  }
  expect(jobs[0]).not.toMatch(
    /update-(apple|play)-store-metadata|publish-apps|update-testflight/
  );
  expect(
    jobs[0].indexOf("Reject incompatible metadata operations")
  ).toBeLessThan(jobs[0].indexOf("secrets."));
});
