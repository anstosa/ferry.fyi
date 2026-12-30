// @vitest-environment node

import { Buffer } from "node:buffer";
import { createHash, generateKeyPairSync } from "node:crypto";

import { describe, expect, it, vi } from "vitest";

import { createAppStoreConnectTokenProvider } from "../../scripts/update-app-store-description.mjs";
import {
  syncAppStoreScreenshots,
  validateAppStoreScreenshots
} from "../../scripts/update-app-store-screenshots.mjs";

const apiOrigin = "https://api.appstoreconnect.apple.com";
const placementPath =
  "/v1/appStoreVersionLocalizations/draft-english/placements";
const draftId = "draft-ios";
const versionName = "3.8";
const profiles = [
  {
    profile: "iphone",
    platform: "IPHONE_APP_STORE",
    displayClassId: "IPHONE_DYNAMIC_ISLAND_MEDIUM_DISPLAY",
    placementGroup: "phone-group-from-catalog",
    specId: "iphone-jpeg-spec",
    width: 1179,
    height: 2556
  },
  {
    profile: "ipad",
    platform: "IPAD_APP_STORE",
    displayClassId: "IPAD_13_DISPLAY",
    placementGroup: "tablet-group-from-catalog",
    specId: "ipad-jpeg-spec",
    width: 2064,
    height: 2752
  },
  {
    profile: "iphone-large",
    platform: "IPHONE_APP_STORE",
    displayClassId: "large-phone-display-from-catalog",
    placementGroup: "IPHONE_FACE_ID_LARGE_PROFILE",
    specId: "large-iphone-jpeg-spec",
    width: 1242,
    height: 2688
  }
] as const;

// construct a jpeg frame header with distinct fixture bytes
const makeScreenshots = (selectedProfiles = profiles.slice(0, 2)) =>
  selectedProfiles.flatMap(({ profile, width, height }) =>
    Array.from({ length: 6 }, (_, index) => {
      const bytes = Buffer.from([
        0xff,
        0xd8,
        0xff,
        0xc0,
        0,
        8,
        8,
        0,
        0,
        0,
        0,
        index,
        0xff,
        0xd9
      ]);
      bytes.writeUInt16BE(height, 7);
      bytes.writeUInt16BE(width, 9);
      const shot = `0${index + 1}-scene`;
      return {
        profile,
        shot,
        bytes,
        width,
        height,
        fileName: `${shot}.jpg`,
        sha256: createHash("sha256").update(bytes).digest("hex")
      };
    })
  );

// model apple's supported groups and native dimensions
const makeCatalog = () => {
  const groupIds = profiles.map(({ placementGroup }) => placementGroup);
  return {
    features: [
      {
        featureId: "APP_STORE_VERSIONS",
        placementPolicies: [
          {
            placementType: "APP_SCREENSHOT",
            groupLimits: [{ groupIds, maxCount: 10 }]
          }
        ]
      }
    ],
    placementProfileGroups: profiles.map(
      ({ platform, displayClassId, placementGroup }) => ({
        platform,
        displayClassId,
        placementProfileGroupId: placementGroup
      })
    ),
    placementTypes: [
      {
        placementTypeId: "APP_SCREENSHOT",
        acceptsAssetCategories: ["APP_SCREENSHOTS_AND_PREVIEWS"],
        specMappings: profiles.map(({ placementGroup, specId }) => ({
          placementGroupId: placementGroup,
          specs: [specId]
        }))
      }
    ],
    imageSpecs: profiles.map(({ specId, width, height }) => ({
      specId,
      fileExtensions: ["jpg"],
      maxFileSize: 8_000_000,
      dimensions: {
        minWidth: width,
        maxWidth: width,
        minHeight: height,
        maxHeight: height
      }
    }))
  };
};

// model the live placement and image state in provider responses
const mockApple = (
  options: {
    rejectLastImage?: boolean;
    limitedCatalog?: boolean;
    includeLargePhone?: boolean;
    activePlacements?: "ready" | "has-details";
    draftChange?: "state" | "app-id" | "version-id" | "localization-id";
    authorize?: (authorization: string | null) => boolean;
    placementOutcome?:
      "wait-iphone" | "stuck-iphone" | "fail-ipad" | "wrong-iphone-order";
  } = {}
) => {
  const screenshots = makeScreenshots(
    options.includeLargePhone ? [...profiles] : profiles.slice(0, 2)
  );
  const catalog = makeCatalog();
  const uploads: {
    id: string;
    offset: number;
    body: Buffer;
    headers: Headers;
  }[] = [];
  const writes: { method: string; path: string; body: unknown }[] = [];
  const imageLookups: string[] = [];
  const placementOrderRequests: string[][] = [];
  let firstScreenshotReads = 0;
  let ipadPlacementFailed = false;
  const assets = new Map<
    string,
    {
      id: string;
      attributes: {
        state: string;
        referenceName: string;
        fileName: string;
        fileSize: number;
        category: string;
        specId?: string;
        imageAsset?: { width: number; height: number };
        uploadOperations?: unknown[];
      };
    }
  >();
  const [phone, pad, largePhone] = profiles;
  const screenshotState = options.activePlacements
    ? "ACTIVE"
    : "PARENT_PREPARE_FOR_SUBMISSION";
  // create an existing screenshot or preview placement
  const placement = (id: string, group: string, imageId?: string) => ({
    id,
    attributes: {
      placementGroup: group,
      placementType: imageId ? "APP_SCREENSHOT" : "APP_PREVIEW",
      state: imageId ? screenshotState : "FAILED",
      stateDetails:
        imageId && options.activePlacements === "has-details"
          ? [{ message: "placement needs attention" }]
          : ([] as { message: string }[])
    },
    relationships: imageId ? { image: { data: { id: imageId } } } : {}
  });
  const placements = [
    placement("preview-phone-a", phone.placementGroup),
    placement("preview-phone-b", phone.placementGroup),
    ...Array.from({ length: 6 }, (_, index) =>
      placement(
        `old-phone-${index}`,
        phone.placementGroup,
        `old-phone-image-${index}`
      )
    ),
    placement("old-ipad", pad.placementGroup, "old-ipad-image"),
    placement("preview-large-phone", largePhone.placementGroup),
    ...Array.from({ length: 9 }, (_, index) =>
      placement(
        `old-phone-large-${index}`,
        largePhone.placementGroup,
        `old-phone-large-image-${index}`
      )
    ),
    placement("keep-other-group", "unrelated-profile", "old-other-image")
  ];
  // provide a catalog without the requested ipad size when testing validation
  if (options.limitedCatalog) {
    catalog.imageSpecs = catalog.imageSpecs.filter(
      ({ specId }) => specId !== pad.specId
    );
  }
  // match expected api methods and return provider-shaped data
  const fetchImplementation = vi.fn(
    async (input: string, init: RequestInit) => {
      const url = new URL(input);
      const method = init.method ?? "GET";
      const headers = new Headers(init.headers);
      const path = url.pathname;
      // receive binary ranges on the signed upload origin
      if (url.origin === "https://upload.example.test") {
        const [, id, offset] = path.split("/");
        uploads.push({
          id,
          offset: Number(offset),
          body: Buffer.from(init.body as Uint8Array),
          headers
        });
        return new Response(null, { status: 200 });
      }
      expect(url.origin).toBe(apiOrigin);
      const authorization = headers.get("Authorization");
      // model apple's rejection of expired authentication
      if (options.authorize) {
        // reject before recording any provider write
        if (!options.authorize(authorization)) {
          return Response.json({ errors: [] }, { status: 401 });
        }
      } else {
        expect(authorization).toBe("Bearer fixture-token");
      }
      const body = init.body ? JSON.parse(String(init.body)).data : undefined;
      // retain all mutations for side effect assertions
      if (method !== "GET") {
        writes.push({ method, path, body });
      }
      const draftChanged = imageLookups.length === screenshots.length;
      const appId =
        draftChanged && options.draftChange === "app-id"
          ? "replaced-app"
          : "ferry-app";
      const versionId =
        draftChanged && options.draftChange === "version-id"
          ? "replaced-draft"
          : draftId;
      // resolve the same app before writing any placements
      if (path === "/v1/apps") {
        expect(method).toBe("GET");
        expect(url.searchParams.get("filter[bundleId]")).toBe("fyi.ferry");
        return Response.json({
          data: [
            { type: "apps", id: appId, attributes: { bundleId: "fyi.ferry" } }
          ]
        });
      }
      // model changes during image processing at the placement boundary
      if (path === `/v1/apps/${appId}/appStoreVersions`) {
        expect(method).toBe("GET");
        expect(imageLookups).toHaveLength(screenshots.length);
        expect(url.searchParams.get("filter[platform]")).toBe("IOS");
        expect(url.searchParams.get("filter[versionString]")).toBe(versionName);
        return Response.json({
          data: [
            {
              id: versionId,
              type: "appStoreVersions",
              attributes: {
                platform: "IOS",
                versionString: versionName,
                appStoreState: "PREPARE_FOR_SUBMISSION",
                appVersionState:
                  draftChanged && options.draftChange === "state"
                    ? "WAITING_FOR_REVIEW"
                    : "PREPARE_FOR_SUBMISSION"
              }
            }
          ]
        });
      }
      // return the current en-us localization of the resolved draft
      if (
        path ===
        `/v1/appStoreVersions/${versionId}/appStoreVersionLocalizations`
      ) {
        expect(method).toBe("GET");
        expect(url.searchParams.get("filter[locale]")).toBe("en-US");
        return Response.json({
          data: [
            {
              id:
                draftChanged && options.draftChange === "localization-id"
                  ? "replaced-localization"
                  : "draft-english",
              type: "appStoreVersionLocalizations",
              attributes: { locale: "en-US" }
            }
          ]
        });
      }
      // return the app's library id
      if (path === "/v1/apps/ferry-app/assetLibrary") {
        return Response.json({ data: { id: "ferry-library" } });
      }
      // return apple's reference data
      if (path === "/v1/appAssetLibraryRefData") {
        expect(url.searchParams.get("filter[features]")).toBe(
          "APP_STORE_VERSIONS"
        );
        return Response.json({ data: [{ attributes: catalog }] });
      }
      // resume assets by their immutable manifest hash
      if (path === "/v1/appAssetLibraries/ferry-library/images") {
        const referenceName = url.searchParams.get("filter[referenceName]");
        return Response.json({
          data: [...assets.values()].filter(
            (asset) => asset.attributes.referenceName === referenceName
          )
        });
      }
      // return partitioned upload operations out of byte order
      if (path === "/v1/appAssetLibraryImages" && method === "POST") {
        const id = `asset-${assets.size}`;
        expect(body.relationships.assetLibrary).toEqual({
          data: { type: "appAssetLibraries", id: "ferry-library" }
        });
        const asset = {
          id,
          attributes: {
            ...body.attributes,
            state: "AWAITING_UPLOAD",
            uploadOperations: [5, 0].map((offset) => ({
              method: "PUT",
              url: `https://upload.example.test/${id}/${offset}?signature=fixture`,
              offset,
              length: offset ? body.attributes.fileSize - offset : 5,
              requestHeaders: [{ name: "Content-Type", value: "image/jpeg" }]
            }))
          }
        };
        assets.set(id, asset);
        return Response.json({ data: asset }, { status: 201 });
      }
      // emulate processing and a later successful size check
      if (path.startsWith("/v1/appAssetLibraryImages/")) {
        const id = path.split("/").at(-1)!;
        const asset = assets.get(id)!;
        // verify the commit schema
        if (method === "PATCH") {
          expect(body).toEqual({
            type: "appAssetLibraryImages",
            id,
            attributes: { uploaded: true }
          });
          asset.attributes.state = "UPLOAD_COMPLETE";
          return Response.json({ data: asset });
        }
        imageLookups.push(id);
        const screenshot = screenshots[Number(id.split("-").at(-1))];
        // reject the last image before any draft placement changes
        if (
          options.rejectLastImage &&
          id === `asset-${screenshots.length - 1}`
        ) {
          return Response.json({
            data: {
              id,
              attributes: {
                state: "FAILED",
                stateDetails: { error: "invalid fixture image" }
              }
            }
          });
        }
        const { specId } = profiles.find(
          ({ profile }) => profile === screenshot.profile
        )!;
        Object.assign(asset.attributes, {
          state: "PREPARE_FOR_SUBMISSION",
          specId,
          imageAsset: { width: screenshot.width, height: screenshot.height }
        });
        return Response.json({ data: asset });
      }
      // expose only the requested group and paginate it in order
      if (path === placementPath) {
        const group = url.searchParams.get("filter[placementGroup]");
        expect(url.searchParams.get("sort")).toBe("placementGroupPosition");
        const items = placements.filter(
          ({ attributes }) => attributes.placementGroup === group
        );
        const cursor = Number(url.searchParams.get("cursor") ?? 0);
        const next = new URL(url);
        next.searchParams.set("cursor", String(cursor + 5));
        return Response.json({
          data: items.slice(cursor, cursor + 5).map((item) => {
            // simulate transient or sustained placement processing
            if (
              item.id === "placement-asset-0" &&
              (options.placementOutcome === "stuck-iphone" ||
                (options.placementOutcome === "wait-iphone" &&
                  firstScreenshotReads++ === 0))
            ) {
              return {
                ...item,
                attributes: { ...item.attributes, state: "ASSET_PROCESSING" }
              };
            }
            return item;
          }),
          links: { next: cursor + 5 < items.length ? next.href : null }
        });
      }
      // require an editable group slot and record the replacement
      if (path === "/v1/appAssetLibraryPlacements" && method === "POST") {
        const group = body.attributes.placementGroup;
        expect(imageLookups).toHaveLength(screenshots.length);
        expect(
          placements.filter(
            ({ attributes }) =>
              attributes.placementGroup === group &&
              attributes.placementType === "APP_SCREENSHOT"
          ).length
        ).toBeLessThan(10);
        expect(body.relationships.appStoreVersionLocalization).toEqual({
          data: { type: "appStoreVersionLocalizations", id: "draft-english" }
        });
        const imageId = body.relationships.image.data.id;
        const canFail =
          options.placementOutcome === "fail-ipad" && imageId === "asset-11";
        // assign a different placement id on the retry
        const id =
          canFail && ipadPlacementFailed
            ? "placement-asset-11-retry"
            : `placement-${imageId}`;
        const entry = placement(id, group, imageId);
        // fail the first placement while retaining its processed image
        if (canFail && !ipadPlacementFailed) {
          ipadPlacementFailed = true;
          entry.attributes.state = "FAILED";
          entry.attributes.stateDetails = [
            { message: "screenshot placement rejected" }
          ];
        }
        placements.push(entry);
        return Response.json({ data: entry }, { status: 201 });
      }
      // delete only requested screenshot placements
      if (
        path.startsWith("/v1/appAssetLibraryPlacements/") &&
        method === "DELETE"
      ) {
        const id = path.split("/").at(-1);
        const index = placements.findIndex((item) => item.id === id);
        expect(index).toBeGreaterThanOrEqual(0);
        expect(placements[index].attributes.placementType).toBe(
          "APP_SCREENSHOT"
        );
        expect(id).toMatch(/^(old-(phone|ipad).*|placement-asset-11)$/);
        placements.splice(index, 1);
        return new Response(null, { status: 204 });
      }
      // apply the ordering request for one draft group
      if (
        path === "/v1/appAssetLibraryPlacementOrderingRequests" &&
        method === "POST"
      ) {
        const ids = body.relationships.orderedPlacements.data.map(
          ({ id }: { id: string }) => id
        );
        const group = body.attributes.placementGroup;
        expect(body.relationships.appStoreVersionLocalization.data.id).toBe(
          "draft-english"
        );
        expect(ids).toHaveLength(
          placements.filter(
            ({ attributes }) => attributes.placementGroup === group
          ).length
        );
        placementOrderRequests.push(ids);
        const actualOrder =
          options.placementOutcome === "wrong-iphone-order" &&
          group === phone.placementGroup
            ? [...ids].reverse()
            : ids;
        placements.sort(
          (a, b) => actualOrder.indexOf(a.id) - actualOrder.indexOf(b.id)
        );
        return Response.json(
          { data: { id: "ordering-request" } },
          { status: 201 }
        );
      }
      throw new Error(
        `Unexpected fixture request ${method} ${url.origin}${path}`
      );
    }
  );
  return {
    placements,
    screenshots,
    writes,
    uploads,
    placementOrderRequests,
    fetchImplementation,
    options: {
      appId: "ferry-app",
      bundleId: "fyi.ferry",
      versionId: draftId,
      versionName,
      localizationId: "draft-english",
      screenshots,
      token: "fixture-token",
      fetchImplementation,
      waitImplementation: vi.fn(async () => undefined),
      pollAttempts: 1
    }
  };
};

describe("App Store screenshot asset updates", () => {
  // replace both sets without replaying writes when authentication refreshes
  it("uploads exact byte ranges, preserves previews and other sizes, and verifies order", async () => {
    const start = 1_700_000_000;
    let time = start;
    let denied = 0;
    const issuedAt = new Set<number>();
    const { privateKey } = generateKeyPairSync("ec", {
      namedCurve: "prime256v1"
    });
    const token = createAppStoreConnectTokenProvider({
      issuerId: "fixture-issuer",
      keyId: "fixture-key",
      privateKey,
      now: () => time
    });
    const apple = mockApple({
      // validate the token lifetime at the time of each api call
      authorize: (authorization) => {
        const encoded = authorization?.match(
          /^Bearer [^.]+\.([^.]+)\.[^.]+$/
        )?.[1];
        // record requests that would have been rejected by apple
        if (!encoded) {
          denied++;
          return false;
        }
        const { iat, exp } = JSON.parse(
          Buffer.from(encoded, "base64url").toString()
        );
        issuedAt.add(iat);
        const allowed = iat <= time && time < exp;
        // catch refresh strategies that first send an expired token
        if (!allowed) {
          denied++;
        }
        return allowed;
      }
    });
    const options = {
      ...apple.options,
      token,
      // advance past the original token while apple processes the first asset
      waitImplementation: () => {
        time = start + 20 * 60;
        return Promise.resolve();
      }
    };
    await expect(syncAppStoreScreenshots(options)).resolves.toEqual([
      {
        profile: "iphone",
        placementGroup: "phone-group-from-catalog",
        screenshotCount: 6
      },
      {
        profile: "ipad",
        placementGroup: "tablet-group-from-catalog",
        screenshotCount: 6
      }
    ]);
    expect([...issuedAt]).toEqual([start, start + 20 * 60]);
    expect(denied).toBe(0);
    expect(apple.writes).toHaveLength(45);
    expect(apple.uploads).toHaveLength(24);
    // verify that each binary request carries only its signed headers
    for (const upload of apple.uploads) {
      const index = Number(upload.id.split("-").at(-1));
      const expected = apple.screenshots[index].bytes;
      expect(
        upload.body.equals(
          expected.subarray(upload.offset, upload.offset + upload.body.length)
        )
      ).toBe(true);
      expect([...upload.headers.entries()]).toEqual([
        ["content-type", "image/jpeg"]
      ]);
    }
    expect(apple.placementOrderRequests).toEqual([
      [
        "preview-phone-a",
        "preview-phone-b",
        ...Array.from({ length: 6 }, (_, index) => `placement-asset-${index}`)
      ],
      Array.from({ length: 6 }, (_, index) => `placement-asset-${index + 6}`)
    ]);
    expect(apple.placements.some(({ id }) => id === "keep-other-group")).toBe(
      true
    );
    expect(
      apple.placements.filter(
        ({ attributes }) =>
          attributes.placementGroup === profiles[2].placementGroup
      )
    ).toHaveLength(10);
    const completedWrites = apple.writes.length;
    await syncAppStoreScreenshots(options);
    expect(apple.writes).toHaveLength(completedWrites);
    expect(denied).toBe(0);
  });

  // replace the inherited set by its exact placement group and verify its order
  it("updates six large iPhone screenshots alongside the existing two profiles", async () => {
    const apple = mockApple({
      includeLargePhone: true,
      activePlacements: "ready"
    });
    const { placementGroup } = profiles[2];
    const onProgress = vi.fn();
    const result = await syncAppStoreScreenshots({
      ...apple.options,
      onProgress
    });
    expect(
      result.map(({ profile, screenshotCount }) => [profile, screenshotCount])
    ).toEqual([
      ["iphone", 6],
      ["ipad", 6],
      ["iphone-large", 6]
    ]);
    expect(result[2].placementGroup).toBe(placementGroup);
    expect(apple.uploads).toHaveLength(36);
    const expectedOrder = [
      "preview-large-phone",
      ...Array.from(
        { length: 6 },
        (_, index) => `placement-asset-${index + 12}`
      )
    ];
    expect(
      apple.placements
        .filter(
          ({ attributes }) => attributes.placementGroup === placementGroup
        )
        .map(({ id }) => id)
    ).toEqual(expectedOrder);
    expect(apple.placementOrderRequests[2]).toEqual(expectedOrder);
    expect(apple.placements.some(({ id }) => id === "keep-other-group")).toBe(
      true
    );
    expect(onProgress).toHaveBeenLastCalledWith([
      expect.objectContaining({ profile: "iphone", phase: "verified" }),
      expect.objectContaining({ profile: "ipad", phase: "verified" }),
      expect.objectContaining({
        profile: "iphone-large",
        phase: "verified",
        verifiedPlacementIds: expectedOrder
      })
    ]);
  });

  // reject partial large phone sets and other native dimensions before writes
  it("preflights optional large iPhone coverage and frame dimensions", async () => {
    const apple = mockApple({ includeLargePhone: true });
    const { screenshots } = apple;
    await expect(
      syncAppStoreScreenshots({
        ...apple.options,
        screenshots: screenshots.slice(0, -1)
      })
    ).rejects.toThrow("Expected six large iPhone screenshots");
    await expect(
      syncAppStoreScreenshots({
        ...apple.options,
        screenshots: [
          ...screenshots.slice(0, -1),
          { ...screenshots[17], bytes: screenshots[0].bytes }
        ]
      })
    ).rejects.toThrow(
      "iphone-large/06-scene has invalid native JPEG dimensions"
    );
    expect(apple.fetchImplementation).not.toHaveBeenCalled();
  });

  // reject active labels that still carry provider failure details
  it("rejects ACTIVE placements with state details", async () => {
    const apple = mockApple({ activePlacements: "has-details" });
    await expect(syncAppStoreScreenshots(apple.options)).rejects.toThrow(
      "Unexpected App Store screenshot placement state ACTIVE"
    );
  });

  // keep staged images and all placements when the editable target changes
  it.each([
    ["state", "not an editable iOS draft"],
    ["app-id", "draft or en-US localization changed"],
    ["version-id", "draft or en-US localization changed"],
    ["localization-id", "draft or en-US localization changed"]
  ] as const)(
    "blocks changed draft %s after processing and before placement writes",
    async (draftChange, error) => {
      const apple = mockApple({ draftChange });
      const original = structuredClone(apple.placements);
      const onProgress = vi.fn();
      await expect(
        syncAppStoreScreenshots({ ...apple.options, onProgress })
      ).rejects.toThrow(error);
      expect(apple.uploads).toHaveLength(24);
      expect(apple.writes).toHaveLength(24);
      expect(
        apple.writes.every(({ path }) =>
          path.startsWith("/v1/appAssetLibraryImages")
        )
      ).toBe(true);
      expect(apple.placements).toEqual(original);
      expect(onProgress).toHaveBeenLastCalledWith([
        expect.objectContaining({
          phase: "blocked",
          profile: "iphone",
          appId: "ferry-app",
          versionId: draftId,
          localizationId: "draft-english",
          error: expect.stringContaining(error)
        })
      ]);
    }
  );

  // reject callers without the verified target identity before contacting apple
  it("requires a verified draft identity before staging images", async () => {
    const apple = mockApple();
    await expect(
      syncAppStoreScreenshots({ ...apple.options, versionId: "" })
    ).rejects.toThrow("requires the exact app, iOS version, localization");
    expect(apple.fetchImplementation).not.toHaveBeenCalled();
  });

  // wait for matching screenshot placements without checking preview readiness
  it("polls a processing placement through ready state", async () => {
    const apple = mockApple({ placementOutcome: "wait-iphone" });
    await expect(syncAppStoreScreenshots(apple.options)).resolves.toHaveLength(
      2
    );
    expect(apple.options.waitImplementation).toHaveBeenCalledTimes(13);
  });

  // show partial progress and replace only the failed placement on retry
  it("reports a failed placement and reuses its image on an idempotent retry", async () => {
    const apple = mockApple({ placementOutcome: "fail-ipad" });
    const { placementGroup } = profiles[1];
    const preview = structuredClone(apple.placements[0]);
    preview.id = "preview-ipad";
    preview.attributes.placementGroup = placementGroup;
    apple.placements.push(preview);
    const onProgress = vi.fn();
    await expect(
      syncAppStoreScreenshots({ ...apple.options, onProgress })
    ).rejects.toThrow("screenshot placement rejected");
    expect(onProgress).toHaveBeenCalledTimes(3);
    expect(onProgress.mock.calls[0]?.[0]).toEqual([
      {
        profile: "iphone",
        placementGroup: "phone-group-from-catalog",
        phase: "updating",
        failedPlacementIds: [],
        previousPlacementIds: [
          "preview-phone-a",
          "preview-phone-b",
          ...Array.from({ length: 6 }, (_, index) => `old-phone-${index}`)
        ],
        desiredImageIds: Array.from(
          { length: 6 },
          (_, index) => `asset-${index}`
        )
      }
    ]);
    expect(onProgress).toHaveBeenLastCalledWith([
      expect.objectContaining({
        profile: "iphone",
        phase: "verified",
        verifiedPlacementIds: apple.placementOrderRequests[0]
      }),
      {
        profile: "ipad",
        placementGroup: "tablet-group-from-catalog",
        phase: "updating",
        failedPlacementIds: [],
        previousPlacementIds: ["old-ipad", "preview-ipad"],
        desiredImageIds: Array.from(
          { length: 6 },
          (_, index) => `asset-${index + 6}`
        )
      }
    ]);
    const failedId = "placement-asset-11";
    const replacementId = "placement-asset-11-retry";
    const before = structuredClone(apple.placements);
    const firstWriteCount = apple.writes.length;
    const firstUploadCount = apple.uploads.length;
    await expect(
      syncAppStoreScreenshots({ ...apple.options, onProgress })
    ).resolves.toHaveLength(2);
    expect(apple.uploads).toHaveLength(firstUploadCount);
    const { writes, placements } = apple;
    expect(
      writes.slice(firstWriteCount).map(({ method, path }) => [method, path])
    ).toEqual([
      ["DELETE", `/v1/appAssetLibraryPlacements/${failedId}`],
      ["POST", "/v1/appAssetLibraryPlacements"],
      ["POST", "/v1/appAssetLibraryPlacementOrderingRequests"]
    ]);
    expect(writes[firstWriteCount + 1].body).toMatchObject({
      attributes: { placementGroup, placementType: "APP_SCREENSHOT" },
      relationships: { image: { data: { id: "asset-11" } } }
    });
    expect(placements.filter(({ id }) => id !== replacementId)).toEqual(
      before.filter(({ id }) => id !== failedId)
    );
    const expectedOrder = [
      "preview-ipad",
      ...Array.from(
        { length: 5 },
        (_, index) => `placement-asset-${index + 6}`
      ),
      replacementId
    ];
    expect(apple.placementOrderRequests.at(-1)).toEqual(expectedOrder);
    expect(onProgress).toHaveBeenLastCalledWith([
      expect.objectContaining({ profile: "iphone", phase: "verified" }),
      expect.objectContaining({
        profile: "ipad",
        phase: "verified",
        failedPlacementIds: [failedId],
        verifiedPlacementIds: expectedOrder
      })
    ]);
    const completedWrites = writes.length;
    await syncAppStoreScreenshots(apple.options);
    expect(writes).toHaveLength(completedWrites);
    expect(apple.uploads).toHaveLength(firstUploadCount);
  });

  // enforce the poll limit and reject incorrect readback order
  it.each([
    ["stuck-iphone", "placement processing did not finish for iphone"],
    ["wrong-iphone-order", "expected screenshot order for iphone"]
  ] as const)(
    "rejects %s without verifying the next group",
    async (placementOutcome, error) => {
      const apple = mockApple({ placementOutcome });
      const onProgress = vi.fn();
      await expect(
        syncAppStoreScreenshots({ ...apple.options, onProgress })
      ).rejects.toThrow(error);
      expect(apple.placementOrderRequests).toHaveLength(1);
      expect(onProgress).toHaveBeenCalledTimes(1);
    }
  );

  // fail before touching either draft placement group on image rejection
  it("keeps prior placements when the last image fails processing", async () => {
    const apple = mockApple({ rejectLastImage: true });
    const original = structuredClone(apple.placements);
    await expect(syncAppStoreScreenshots(apple.options)).rejects.toThrow(
      "invalid fixture image"
    );
    expect(apple.placements).toEqual(original);
    expect(
      apple.writes.some(({ path }) =>
        path.startsWith("/v1/appAssetLibraryPlacement")
      )
    ).toBe(false);
  });

  // validate the api catalog before reserving images
  it("rejects a missing native size before any writes", async () => {
    const apple = mockApple({ limitedCatalog: true });
    await expect(syncAppStoreScreenshots(apple.options)).rejects.toThrow(
      "2064x2752"
    );
    expect(apple.writes).toEqual([]);
  });

  // reject altered or incomplete local assets before provider calls
  it("preflights native geometry, manifest hashes and coverage", async () => {
    const apple = mockApple();
    const [first, ...remaining] = apple.screenshots;
    expect(() => validateAppStoreScreenshots(remaining)).toThrow(
      "six iPhone and six iPad"
    );
    await expect(
      syncAppStoreScreenshots({
        ...apple.options,
        screenshots: [{ ...first, sha256: "wrong hash" }, ...remaining]
      })
    ).rejects.toThrow("SHA-256");
    expect(apple.fetchImplementation).toHaveBeenCalledTimes(0);
    expect(() =>
      validateAppStoreScreenshots([
        { ...first, bytes: apple.screenshots[6].bytes },
        ...remaining
      ])
    ).toThrow("native JPEG dimensions");
  });
});
