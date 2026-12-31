// @vitest-environment node
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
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
  width: 1024,
  height: 500
};
const types = ["PRODUCT_PAGE_HEADER_ASSET", "APP_STORE_SEARCH_RESULTS_ASSET"];

const artwork = Object.fromEntries(
  types.map((type, index) => [
    type,
    {
      width: 3840,
      height: index === 0 ? 1646 : 2560,
      bytes: Buffer.from(type),
      sha256: createHash("sha256").update(type).digest("hex"),
      path: index === 0 ? "header.png" : "search.png"
    }
  ])
);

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

const expectedPlacements = Object.fromEntries(
  types.map((type) => [type, { id: `old-${type}`, imageId: "old-image" }])
);

// emulate two dedicated image resources and localized placement ids
function apple({
  occupied = false,
  details = false,
  upload = false,
  rejectSearch = false,
  concurrent = false,
  clearBeforeDelete = false,
  loseDeleteResponse = false,
  loseCreateResponse = false,
  failProcessing = false
} = {}) {
  const placements = new Map<string, string>();
  const ids = new Map<string, string>();
  let nextId = 0;
  // retain the initial universal artwork in both occupied wells
  if (occupied) {
    for (const type of types) {
      placements.set(type, "old-image");
      ids.set(type, `old-${type}`);
    }
  }
  let pending = upload;
  let current = types[0];
  let searchReads = 0;
  let headerReads = 0;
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
      specMappings: [
        { placementGroupId: "ios", specs: ["universal", placementTypeId] }
      ]
    })),
    imageSpecs: [...types, "universal"].map((specId) => {
      const { width, height } = artwork[specId] ?? {
        width: 5244,
        height: 2950
      };
      return {
        specId,
        universalAsset: specId === "universal",
        dimensions: {
          minWidth: width,
          maxWidth: width,
          minHeight: height,
          maxHeight: height
        },
        fileExtensions: ["png"],
        maxFileSize: 50_000_000
      };
    })
  };
  // exercise the real shared app and exact version lookup
  const transfer = vi.fn((url: string, options: RequestInit) => {
    const { pathname, searchParams } = new URL(url);
    // accept only the exact signed range without api credentials
    if (pathname === "/signed") {
      expect(options.method).toBe("PUT");
      expect(options.headers).toEqual({ "Content-Type": "image/png" });
      expect(options.body).toEqual(artwork[current].bytes);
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
    // resolve the placement from the requested content hash
    if (
      pathname === "/v1/appAssetLibraries/library/images" ||
      pathname.startsWith("/v1/appAssetLibraryImages/") ||
      pathname === "/v1/appAssetLibraryImages"
    ) {
      // match the exact requested reference on each lookup
      if (pathname.endsWith("/images")) {
        current = types.find(
          (type) =>
            searchParams.get("filter[referenceName]") ===
            `ferry-fyi-banner-${artwork[type].sha256}`
        )!;
      }
      const image = artwork[current];
      const specId = current;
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
        id: `new-${current}`,
        attributes: {
          referenceName: `ferry-fyi-banner-${image.sha256}`,
          category: "CREATIVE_ASSETS",
          fileSize: image.bytes.length,
          specId: failProcessing && current === types[1] ? "bad-spec" : specId,
          state: "PREPARE_FOR_SUBMISSION",
          imageAsset: { width: image.width, height: image.height }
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
              length: image.bytes.length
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
      // simulate a concurrent search replacement after header was linked
      if (type === types[1] && ++searchReads === 3 && concurrent) {
        placements.set(type, "concurrent-image");
        ids.set(type, "concurrent-id");
      }
      // simulate an independent clear between the last check and the detach guard
      if (type === types[0] && ++headerReads === 4 && clearBeforeDelete) {
        ids.delete(type);
        placements.delete(type);
      }
      const id = placements.get(type);
      return Response.json({
        data: id
          ? [
              {
                id: ids.get(type),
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
    // remove only an existing placement by id
    if (
      pathname.startsWith("/v1/appAssetLibraryPlacements/") &&
      options.method === "DELETE"
    ) {
      const type = types.find(
        (slot) => ids.get(slot) === pathname.split("/").at(-1)
      )!;
      expect(type).toBeTruthy();
      ids.delete(type);
      placements.delete(type);
      // simulate a lost acknowledgement after a provider write
      if (loseDeleteResponse) {
        throw new Error("Connection lost");
      }
      return new Response(null, { status: 204 });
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
      // fail only the replacement, allowing the prior image to be restored
      if (
        rejectSearch &&
        data.attributes.placementType === types[1] &&
        data.relationships.image.data.id !== "old-image"
      ) {
        return Response.json({}, { status: 409 });
      }
      expect(placements.has(data.attributes.placementType)).toBe(false);
      placements.set(
        data.attributes.placementType,
        data.relationships.image.data.id
      );
      const id = String(++nextId);
      ids.set(data.attributes.placementType, id);
      // simulate an ambiguous empty-well insertion
      if (loseCreateResponse) {
        throw new Error("Connection lost");
      }
      return Response.json({ data: { id } });
    }
    throw new Error("Unexpected Apple request");
  });
  return { transfer, placements, ids, attributes };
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
      "store-metadata/apple/en-US/creative-assets/header.png"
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
          width: 3840,
          height: 1646,
          channels: 4,
          background: "#116644"
        }
      })
        .png()
        .toFile(applePath);
      await expect(readBanner("apple", root)).rejects.toThrow("opaque");
      // reject sharing the header canvas with the taller search slot
      await sharp({
        create: {
          width: 3840,
          height: 1646,
          channels: 3,
          background: "#116644"
        }
      })
        .png()
        .toFile(applePath);
      await writeFile(
        join(dirname(applePath), "search.png"),
        await readFile(applePath)
      );
      await expect(readBanner("apple", root)).rejects.toThrow("3840x2560");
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
      image: artwork,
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
    const { transfer } = apple({ upload: true });
    const report = {};
    await updateAppleBanner({
      image: artwork,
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

  // exercise independent dedicated placements and recheck on retry
  it("links both placements idempotently in an existing en-US draft", async () => {
    const { transfer, placements } = apple();
    const settings = {
      image: artwork,
      report: {},
      transfer,
      token: "fixture",
      versionName: "3.8"
    };
    await updateAppleBanner(settings);
    await updateAppleBanner(settings);
    expect(settings.report).toMatchObject({ status: "draft-verified" });
    expect(Object.fromEntries(placements)).toEqual(
      Object.fromEntries(types.map((t) => [t, `new-${t}`]))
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

  // bind both wells to the exact preflight pair before changing the first
  it.each([
    { field: "id", value: "new-placement" },
    { field: "imageId", value: "new-image" },
    { field: "missing", value: "" }
  ])(
    "stops on a stale or missing inspected search identity ($field)",
    async ({ field, value }) => {
      const { transfer, placements, ids } = apple({ occupied: true });
      const inspection: { placements?: Record<string, unknown> } = {};
      const settings = {
        image: artwork,
        report: inspection,
        transfer,
        token: "fixture",
        versionName: "3.8"
      };
      await updateAppleBanner({ ...settings, inspect: true });
      // simulate a replacement after inspection
      if (field === "id") {
        ids.set(types[1], value);
      }
      // simulate a different linked creative before apply
      if (field === "imageId") {
        placements.set(types[1], value);
      }
      await expect(
        updateAppleBanner({
          ...settings,
          report: {},
          expectedPlacements:
            field === "missing" ? undefined : inspection.placements
        })
      ).rejects.toThrow("changed since inspection");
      expect(
        transfer.mock.calls.every(([, options]) => options.method === "GET")
      ).toBe(true);
    }
  );

  // reject malformed scope without even opening the provider session
  it.each([
    {},
    null,
    { ...expectedPlacements, other: null },
    { ...expectedPlacements, [types[0]]: { id: "missing-image" } }
  ])("rejects malformed placement inventory %#", async (snapshot) => {
    const { transfer } = apple();
    await expect(
      updateAppleBanner({
        image: artwork,
        report: {},
        transfer,
        token: "fixture",
        versionName: "3.8",
        expectedPlacements: snapshot
      })
    ).rejects.toThrow("placement");
    expect(transfer).not.toHaveBeenCalled();
  });

  // keep the mutation journal empty when the final identity guard rejects a removal
  it("preserves another editor's clear immediately before detach", async () => {
    const { transfer, placements } = apple({
      occupied: true,
      clearBeforeDelete: true
    });
    const report = {};
    await expect(
      updateAppleBanner({
        image: artwork,
        report,
        transfer,
        token: "fixture",
        versionName: "3.8",
        expectedPlacements
      })
    ).rejects.toThrow("changed before removal");
    expect(placements.has(types[0])).toBe(false);
    expect(placements.get(types[1])).toBe("old-image");
    expect(report).not.toHaveProperty("rollback");
    expect(
      transfer.mock.calls.every(([, options]) => options.method === "GET")
    ).toBe(true);
  });

  // avoid guessing whether a network failure reached apple
  it.each(["DELETE", "POST"])(
    "reports an unconfirmed %s without a compensating write",
    async (method) => {
      const occupied = method === "DELETE";
      const { transfer } = apple({
        occupied,
        loseDeleteResponse: occupied,
        loseCreateResponse: !occupied
      });
      const report = {};
      await expect(
        updateAppleBanner({
          image: artwork,
          report,
          transfer,
          token: "fixture",
          versionName: "3.8",
          expectedPlacements: occupied ? expectedPlacements : undefined
        })
      ).rejects.toThrow("Connection lost");
      expect(report).toMatchObject({
        status: "placement-write-unverified",
        unverifiedWrite: { method, placementType: types[0] }
      });
      expect(report).not.toHaveProperty("rollback");
      expect(
        transfer.mock.calls.filter(([, options]) => options.method !== "GET")
      ).toHaveLength(1);
    }
  );

  // replace only the two originally occupied creative placements
  it("replaces shared artwork with the two matching dedicated images", async () => {
    const { transfer, placements } = apple({ occupied: true });
    const report = {};
    await updateAppleBanner({
      image: artwork,
      expectedPlacements,
      report,
      transfer,
      token: "fixture",
      versionName: "3.8"
    });
    expect([...placements.entries()]).toEqual(
      types.map((type) => [type, `new-${type}`])
    );
    expect(report).toMatchObject({
      status: "draft-verified",
      targets: types.map((type) => ({
        specId: type,
        imageId: `new-${type}`,
        sha256: artwork[type].sha256,
        assetState: "PREPARE_FOR_SUBMISSION"
      }))
    });
    expect(
      transfer.mock.calls
        .filter(([, opts]) => opts.method === "DELETE")
        .map(([url]) => new URL(url).pathname)
    ).toEqual(types.map((type) => `/v1/appAssetLibraryPlacements/old-${type}`));
  });

  // confirm both target dimensions and specs before touching either existing placement
  it("preserves both wells when Apple processes the wrong search spec", async () => {
    const { transfer, placements } = apple({
      occupied: true,
      failProcessing: true
    });
    await expect(
      updateAppleBanner({
        image: artwork,
        expectedPlacements,
        report: {},
        transfer,
        token: "fixture",
        versionName: "3.8"
      })
    ).rejects.toThrow("verification failed");
    expect(
      transfer.mock.calls.every(([, options]) => options.method === "GET")
    ).toBe(true);
    expect([...placements.values()]).toEqual(["old-image", "old-image"]);
  });

  // recover the former library links after a failed second post
  it("restores both prior image references when replacement of the second slot fails", async () => {
    const { transfer, placements } = apple({
      occupied: true,
      rejectSearch: true
    });
    const report = {};
    await expect(
      updateAppleBanner({
        image: artwork,
        expectedPlacements,
        report,
        transfer,
        token: "fixture",
        versionName: "3.8"
      })
    ).rejects.toThrow("409");
    expect(report).toMatchObject({ status: "rolled-back" });
    expect([...placements.values()]).toEqual(["old-image", "old-image"]);
    expect(
      transfer.mock.calls
        .filter(([, options]) => options.method === "DELETE")
        .every(([url]) =>
          new URL(url).pathname.startsWith("/v1/appAssetLibraryPlacements/")
        )
    ).toBe(true);
  });

  // never detach a concurrently changed second placement
  it("restores only our header change when another editor changes search", async () => {
    const { transfer, placements } = apple({
      occupied: true,
      concurrent: true
    });
    const report = {};
    await expect(
      updateAppleBanner({
        image: artwork,
        expectedPlacements,
        report,
        transfer,
        token: "fixture",
        versionName: "3.8"
      })
    ).rejects.toThrow("changed during upload");
    expect(placements.get(types[0])).toBe("old-image");
    expect(placements.get(types[1])).toBe("concurrent-image");
    expect(report).toMatchObject({ status: "rolled-back" });
  });

  // reject apparent readiness with provider errors
  it("reports processing problems even when Apple returns ACTIVE", async () => {
    const { transfer } = apple({ details: true });
    await expect(
      updateAppleBanner({
        image: artwork,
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
  expect(workflow).toMatch(
    /expected_apple_placements:[\s\S]*?required: false\s+type: string/
  );
  expect(jobs[0]).toContain(
    "APP_STORE_EXPECTED_PLACEMENTS_JSON: " +
      "$" +
      "{{ inputs.expected_apple_placements }}"
  );
  expect(jobs[0]).not.toMatch(
    /update-(apple|play)-store-metadata|publish-apps|update-testflight/
  );
  expect(
    jobs[0].indexOf("Reject incompatible metadata operations")
  ).toBeLessThan(jobs[0].indexOf("secrets."));
});
