import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { setTimeout } from "node:timers/promises";
import { URL, URLSearchParams } from "node:url";

import {
  requestAppStoreConnect,
  updateAppStoreDescription
} from "./update-app-store-description.mjs";

const API_ORIGIN = "https://api.appstoreconnect.apple.com";
const ASSET_CATEGORY = "APP_SCREENSHOTS_AND_PREVIEWS";
const PLACEMENT_TYPE = "APP_SCREENSHOT";
const SURFACE = "APP_STORE_VERSIONS";
const SCENES_PER_PROFILE = 6;
const PROFILES = {
  iphone: {
    width: 1179,
    height: 2556,
    platform: "IPHONE_APP_STORE",
    displayClassId: "IPHONE_DYNAMIC_ISLAND_MEDIUM_DISPLAY"
  },
  ipad: {
    width: 2064,
    height: 2752,
    platform: "IPAD_APP_STORE",
    displayClassId: "IPAD_13_DISPLAY"
  },
  "iphone-large": {
    width: 1242,
    height: 2688,
    platform: "IPHONE_APP_STORE",
    placementGroupId: "IPHONE_FACE_ID_LARGE_PROFILE"
  }
};
const JPEG_FRAMES = new Set([
  0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc6, 0xc7, 0xc9, 0xca, 0xcb, 0xcd, 0xce, 0xcf
]);

// read the frame size from the jpeg headers
const jpegDimensions = (bytes) => {
  // reject missing jpeg boundaries
  if (
    !Buffer.isBuffer(bytes) ||
    bytes.length < 13 ||
    bytes.readUInt16BE(0) !== 0xffd8 ||
    bytes.readUInt16BE(bytes.length - 2) !== 0xffd9
  ) {
    return null;
  }
  // find a frame before the compressed scan
  for (let offset = 2; offset + 4 <= bytes.length;) {
    // reject malformed segment markers
    if (bytes[offset++] !== 0xff) return null;
    // skip marker fill bytes
    while (bytes[offset] === 0xff) offset++;
    const marker = bytes[offset++];
    // stop at a scan or a truncated segment
    if ([0, 0xda, 0xd9].includes(marker) || offset + 2 > bytes.length) {
      return null;
    }
    const length = bytes.readUInt16BE(offset);
    // require a complete segment
    if (length < 2 || offset + length > bytes.length - 2) return null;
    // extract the dimensions from a frame header
    if (JPEG_FRAMES.has(marker)) {
      return length >= 8
        ? {
            width: bytes.readUInt16BE(offset + 5),
            height: bytes.readUInt16BE(offset + 3)
          }
        : null;
    }
    offset += length;
  }
  return null;
};

// validate complete native sets before app store writes
export const validateAppStoreScreenshots = (screenshots) => {
  const groups = { iphone: [], ipad: [] };
  const hashes = new Set();
  // require a screenshot collection
  if (!Array.isArray(screenshots)) {
    throw new Error("Expected six iPhone and six iPad screenshots");
  }
  // validate the declared identity and bytes of every screenshot
  for (const screenshot of screenshots) {
    const { profile, fileName, shot, bytes, width, height, sha256 } =
      screenshot;
    const expected = Object.hasOwn(PROFILES, profile)
      ? PROFILES[profile]
      : null;
    const dimensions = jpegDimensions(bytes);
    // compare native dimensions with both the profile and the manifest
    if (
      !expected ||
      width !== expected.width ||
      height !== expected.height ||
      dimensions?.width !== width ||
      dimensions?.height !== height
    ) {
      throw new Error(`${profile}/${shot} has invalid native JPEG dimensions`);
    }
    const images = (groups[profile] ??= []);
    // require distinct named and hashed screenshots
    if (
      typeof shot !== "string" ||
      !/^[\w-]+$/.test(shot) ||
      typeof fileName !== "string" ||
      !/^[\w-]+\.jpe?g$/i.test(fileName) ||
      images.some((image) => image.shot === shot) ||
      hashes.has(sha256) ||
      createHash("sha256").update(bytes).digest("hex") !== sha256
    ) {
      throw new Error(
        `${profile}/${shot} has an invalid or duplicate filename, scene, or SHA-256`
      );
    }
    images.push(screenshot);
    hashes.add(sha256);
  }
  // require complete phone and tablet sets
  if (
    groups.iphone.length !== SCENES_PER_PROFILE ||
    groups.ipad.length !== SCENES_PER_PROFILE
  ) {
    throw new Error("Expected six iPhone and six iPad screenshots");
  }
  // require complete large phone coverage when included
  if (
    groups["iphone-large"] &&
    groups["iphone-large"].length !== SCENES_PER_PROFILE
  ) {
    throw new Error("Expected six large iPhone screenshots");
  }
  return groups;
};

// encode a json api resource relationship
const relationship = (type, id) => ({ data: { type, id } });

// read every page without sending credentials to another endpoint
const listResources = async (request, endpoint, query) => {
  const resources = [];
  const visited = new Set();
  let path = `${endpoint}?${new URLSearchParams(query)}`;
  // collect all pages of the same collection
  while (path) {
    // stop on a repeated page
    if (visited.has(path))
      throw new Error(`App Store Connect repeated a page for ${endpoint}`);
    visited.add(path);
    const payload = await request(path);
    // require a collection response
    if (!Array.isArray(payload?.data)) {
      throw new Error(
        `App Store Connect returned an invalid collection for ${endpoint}`
      );
    }
    resources.push(...payload.data);
    const next = payload.links?.next;
    // stop when there are no more pages
    if (!next) break;
    const url = new URL(next, API_ORIGIN);
    // keep authenticated reads on the same apple collection
    if (url.origin !== API_ORIGIN || url.pathname !== endpoint) {
      throw new Error(
        `App Store Connect returned an unexpected page for ${endpoint}`
      );
    }
    path = url.pathname + url.search;
  }
  return resources;
};

// match a device profile to a supported placement group and image specification
const selectGroup = (catalog, profile, images) => {
  const { width, height, platform, displayClassId, placementGroupId } =
    PROFILES[profile];
  const placement = catalog?.placementTypes?.find(
    ({ placementTypeId }) => placementTypeId === PLACEMENT_TYPE
  );
  const policy = catalog?.features
    ?.find(({ featureId }) => featureId === SURFACE)
    ?.placementPolicies?.find(
      ({ placementType }) => placementType === PLACEMENT_TYPE
    );
  // target the inherited large phone slot by its observed group id
  const candidates = (catalog?.placementProfileGroups ?? []).filter(
    (group) =>
      group.platform === platform &&
      (placementGroupId
        ? group.placementProfileGroupId === placementGroupId
        : group.displayClassId === displayClassId)
  );
  const [candidate] = candidates;
  const group = candidate?.placementProfileGroupId;
  const limit = policy?.groupLimits?.find(({ groupIds }) =>
    groupIds.includes(group)
  )?.maxCount;
  const specIds =
    placement?.specMappings
      ?.filter(({ placementGroupId }) => placementGroupId === group)
      .flatMap(({ specs }) => specs) ?? [];
  const specs = (catalog?.imageSpecs ?? []).filter(
    ({ specId, dimensions, fileExtensions, maxFileSize }) =>
      specIds.includes(specId) &&
      dimensions?.minWidth === width &&
      dimensions.maxWidth === width &&
      dimensions.minHeight === height &&
      dimensions.maxHeight === height &&
      images.every(
        ({ fileName, bytes }) =>
          fileExtensions?.some((extension) =>
            fileName
              .toLowerCase()
              .endsWith(`.${extension.toLowerCase().replace(/^\./, "")}`)
          ) && bytes.length <= maxFileSize
      )
  );
  // require one eligible apple group and exact specification
  if (
    candidates.length !== 1 ||
    !group ||
    !placement?.acceptsAssetCategories?.includes(ASSET_CATEGORY) ||
    !Number.isInteger(limit) ||
    limit < images.length ||
    specs.length !== 1 ||
    !specs[0].specId
  ) {
    throw new Error(
      `No unambiguous App Store screenshot placement for ${profile} at ${width}x${height}`
    );
  }
  return { group, limit, specId: specs[0].specId, images, profile };
};

// transfer the complete binary using apple's signed upload instructions
const uploadParts = async (
  fetchImplementation,
  bytes,
  operations,
  fileName
) => {
  const parts = Array.isArray(operations)
    ? [...operations].sort((a, b) => a.offset - b.offset)
    : [];
  let offset = 0;
  // validate the entire range before uploading any parts
  for (const part of parts) {
    // require contiguous positive ranges from a signed https url
    if (
      part.offset !== offset ||
      !Number.isSafeInteger(part.length) ||
      part.length < 1 ||
      offset + part.length > bytes.length ||
      typeof part.url !== "string" ||
      !part.url.startsWith("https://") ||
      part.method !== "PUT" ||
      !Array.isArray(part.requestHeaders)
    ) {
      throw new Error(`Invalid App Store upload operation for ${fileName}`);
    }
    offset += part.length;
  }
  // require all binary bytes in the reservation
  if (offset !== bytes.length)
    throw new Error(`Incomplete App Store upload operations for ${fileName}`);
  // upload exact byte ranges without api authorization
  for (const part of parts) {
    let response;
    // keep signed upload urls out of error output
    try {
      response = await fetchImplementation(part.url, {
        method: part.method,
        headers: Object.fromEntries(
          part.requestHeaders.map(({ name, value }) => [name, value])
        ),
        body: bytes.subarray(part.offset, part.offset + part.length),
        redirect: "error"
      });
    } catch {
      throw new Error(`App Store upload request failed for ${fileName}`);
    }
    // stop before committing a rejected part
    if (!response.ok)
      throw new Error(
        `App Store upload returned ${response.status} for ${fileName}`
      );
  }
};

// reserve or reuse an image and verify its processed size
const prepareImage = async ({
  request,
  fetchImplementation,
  libraryId,
  image,
  specId,
  pollAttempts,
  waitImplementation
}) => {
  const { profile, sha256, bytes, fileName, width, height } = image;
  const referenceName = `ferry-fyi-${profile}-${sha256}`;
  const found = await listResources(
    request,
    `/v1/appAssetLibraries/${encodeURIComponent(libraryId)}/images`,
    { "filter[referenceName]": referenceName }
  );
  const existing = found.find(
    ({ attributes }) =>
      attributes?.referenceName === referenceName &&
      attributes.category === ASSET_CATEGORY &&
      attributes.fileSize === bytes.length &&
      [
        "PREPARE_FOR_SUBMISSION",
        "APPROVED",
        "UPLOAD_COMPLETE",
        "AWAITING_UPLOAD"
      ].includes(attributes.state)
  );
  const type = "appAssetLibraryImages";
  const reserved =
    existing ??
    (
      await request(`/v1/${type}`, "POST", {
        data: {
          type,
          attributes: {
            fileName,
            fileSize: bytes.length,
            category: ASSET_CATEGORY,
            referenceName
          },
          relationships: {
            assetLibrary: relationship("appAssetLibraries", libraryId)
          }
        }
      })
    )?.data;
  // require an id before sending any asset requests
  if (!reserved?.id)
    throw new Error(`App Store image reservation has no ID for ${fileName}`);
  const path = `/v1/${type}/${encodeURIComponent(reserved.id)}`;
  let resource =
    existing?.attributes?.state === "AWAITING_UPLOAD"
      ? (await request(path))?.data
      : reserved;
  // transfer and commit only unsubmitted binary data
  if (resource?.attributes?.state === "AWAITING_UPLOAD") {
    await uploadParts(
      fetchImplementation,
      bytes,
      resource.attributes.uploadOperations,
      fileName
    );
    resource = (
      await request(path, "PATCH", {
        data: { type, id: reserved.id, attributes: { uploaded: true } }
      })
    )?.data;
  }
  // poll processing until the provider confirms the matching image
  for (let attempt = 0; attempt <= pollAttempts; attempt++) {
    const attributes = resource?.attributes;
    // verify the processed image and specification
    if (["PREPARE_FOR_SUBMISSION", "APPROVED"].includes(attributes?.state)) {
      // reject assets processed for different dimensions or specs
      if (
        attributes.specId !== specId ||
        attributes.imageAsset?.width !== width ||
        attributes.imageAsset?.height !== height
      ) {
        throw new Error(
          `App Store processed ${fileName} with the wrong dimensions or specification`
        );
      }
      return reserved.id;
    }
    // report terminal image processing errors
    if (attributes?.state === "FAILED") {
      throw new Error(
        `App Store processing failed for ${fileName}: ${JSON.stringify(attributes.stateDetails ?? {})}`
      );
    }
    // allow only processing states while waiting
    if (
      attributes?.state &&
      !["AWAITING_UPLOAD", "UPLOAD_COMPLETE"].includes(attributes.state)
    ) {
      throw new Error(
        `Unexpected App Store asset state ${attributes.state} for ${fileName}`
      );
    }
    // stop after checking the last provider response
    if (attempt === pollAttempts) break;
    await waitImplementation(2000);
    resource = (await request(path))?.data;
  }
  throw new Error(`App Store image processing did not finish for ${fileName}`);
};

// read ordered placements including any previews in the same group
const readPlacements = async (request, localizationId, group) => {
  const placements = await listResources(
    request,
    `/v1/appStoreVersionLocalizations/${encodeURIComponent(localizationId)}/placements`,
    {
      "filter[placementGroup]": group,
      sort: "placementGroupPosition",
      include: "image"
    }
  );
  // reject unexpected placement scopes before making changes
  if (
    placements.some(
      (item) =>
        !item.id ||
        item.attributes?.placementGroup !== group ||
        !item.attributes.placementType ||
        (item.attributes.placementType === PLACEMENT_TYPE &&
          !item.relationships?.image?.data?.id)
    )
  ) {
    throw new Error(
      `App Store Connect returned invalid placements for ${group}`
    );
  }
  return placements;
};

// verify draft readiness and order while leaving previews out of readiness checks
const verifyPlacements = async ({
  request,
  localizationId,
  group,
  profile,
  desired,
  imageIds,
  pollAttempts,
  waitImplementation
}) => {
  // re-read processing placements within the configured polling window
  for (let attempt = 0; attempt <= pollAttempts; attempt++) {
    const placements = await readPlacements(request, localizationId, group);
    const screenshots = placements.filter(
      ({ attributes }) => attributes.placementType === PLACEMENT_TYPE
    );
    const failed = screenshots.find(
      ({ attributes }) => attributes.state === "FAILED"
    );
    // surface apple's reason for a failed screenshot placement
    if (failed) {
      throw new Error(
        `App Store screenshot placement ${failed.id} failed for ${profile}: ${JSON.stringify(failed.attributes.stateDetails ?? [])}`
      );
    }
    const placementIds = placements.map(({ id }) => id);
    const actualImageIds = screenshots.map(
      ({ relationships }) => relationships.image.data.id
    );
    // require the exact order and image linkage across the group
    if (
      placementIds.join(",") !== desired.join(",") ||
      actualImageIds.join(",") !== imageIds.join(",")
    ) {
      throw new Error(
        `App Store did not return the expected screenshot order for ${profile}`
      );
    }
    // support apple's observed active state after exact draft image and order checks
    const pending = screenshots.filter(({ attributes }) => {
      const details = attributes.stateDetails;
      const hasDetails =
        details != null &&
        (typeof details !== "object" || Object.keys(details).length > 0);
      return (
        attributes.state !== "PARENT_PREPARE_FOR_SUBMISSION" &&
        (attributes.state !== "ACTIVE" || hasDetails)
      );
    });
    // accept verified placements ready in this draft
    if (pending.length === 0) return placementIds;
    const unexpected = pending.find(
      ({ attributes }) => attributes.state !== "ASSET_PROCESSING"
    );
    // stop on an unknown state or a parent that has left draft
    if (unexpected) {
      throw new Error(
        `Unexpected App Store screenshot placement state ${unexpected.attributes.state ?? "(missing)"} for ${profile}`
      );
    }
    // avoid waiting after the final read
    if (attempt === pollAttempts) break;
    await waitImplementation(2000);
  }
  throw new Error(
    `App Store screenshot placement processing did not finish for ${profile}`
  );
};

// update a single screenshot group while retaining previews
const placeImages = async ({
  request,
  localizationId,
  group,
  limit,
  imageIds,
  profile,
  pollAttempts,
  waitImplementation,
  reportProgress
}) => {
  const before = await readPlacements(request, localizationId, group);
  const screenshots = before.filter(
    ({ attributes }) => attributes.placementType === PLACEMENT_TYPE
  );
  const otherIds = before
    .filter(({ attributes }) => attributes.placementType !== PLACEMENT_TYPE)
    .map(({ id }) => id);
  const retained = new Map();
  const stale = [];
  const failedPlacementIds = [];
  // reuse one placement per desired image and identify obsolete screenshots
  for (const placement of screenshots) {
    const imageId = placement.relationships.image.data.id;
    const isDesired = imageIds.includes(imageId);
    // detach failed matches before creating replacements for the same image
    if (isDesired && placement.attributes.state === "FAILED") {
      failedPlacementIds.push(placement.id);
      // retain the first usable match
    } else if (isDesired && !retained.has(imageId)) {
      retained.set(imageId, placement.id);
    } else {
      stale.push(placement.id);
    }
  }
  const progress = {
    profile,
    placementGroup: group,
    previousPlacementIds: before.map(({ id }) => id),
    desiredImageIds: [...imageIds],
    failedPlacementIds
  };
  await reportProgress({ ...progress, phase: "updating" });
  const type = "appAssetLibraryPlacements";
  const appStoreVersionLocalization = relationship(
    "appStoreVersionLocalizations",
    localizationId
  );
  // remove only a screenshot placement from this localization
  const remove = (id) =>
    request(`/v1/${type}/${encodeURIComponent(id)}`, "DELETE");
  // keep the processed assets in the library for their replacements
  for (const id of failedPlacementIds) await remove(id);
  // create missing placements while making only the space each addition needs
  for (const imageId of imageIds.filter((id) => !retained.has(id))) {
    // retain old assets in the library while freeing a full listing slot
    if (retained.size + stale.length >= limit) await remove(stale.shift());
    const response = await request(`/v1/${type}`, "POST", {
      data: {
        type,
        attributes: { placementType: PLACEMENT_TYPE, placementGroup: group },
        relationships: {
          image: relationship("appAssetLibraryImages", imageId),
          appStoreVersionLocalization
        }
      }
    });
    // require the new placement id before continuing
    if (!response?.data?.id)
      throw new Error(
        `App Store screenshot placement has no ID for ${profile}`
      );
    retained.set(imageId, response.data.id);
  }
  // remove remaining obsolete placements only after the replacements exist
  for (const id of stale) await remove(id);
  const desired = [...otherIds, ...imageIds.map((id) => retained.get(id))];
  // keep already verified order on an exact rerun
  if (before.map(({ id }) => id).join(",") !== desired.join(",")) {
    await request("/v1/appAssetLibraryPlacementOrderingRequests", "POST", {
      data: {
        type: "appAssetLibraryPlacementOrderingRequests",
        attributes: { placementGroup: group },
        relationships: {
          orderedPlacements: { data: desired.map((id) => ({ type, id })) },
          appStoreVersionLocalization
        }
      }
    });
  }
  const verifiedPlacementIds = await verifyPlacements({
    request,
    localizationId,
    group,
    profile,
    desired,
    imageIds,
    pollAttempts,
    waitImplementation
  });
  await reportProgress({
    ...progress,
    phase: "verified",
    verifiedPlacementIds
  });
  return { profile, placementGroup: group, screenshotCount: imageIds.length };
};

// stage all images before replacing draft sets
export const syncAppStoreScreenshots = async ({
  appId,
  bundleId,
  versionId,
  versionName,
  localizationId,
  screenshots,
  token,
  fetchImplementation = globalThis.fetch,
  onProgress,
  pollAttempts = 30,
  waitImplementation = setTimeout
}) => {
  const byProfile = validateAppStoreScreenshots(screenshots);
  // establish the exact draft identity before provider calls
  if (
    ![appId, bundleId, versionId, localizationId].every(
      (id) => typeof id === "string" && id.trim()
    ) ||
    typeof versionName !== "string" ||
    !/^\d+\.\d+(?:\.\d+)?$/.test(versionName) ||
    !token ||
    !Number.isInteger(pollAttempts) ||
    pollAttempts < 1
  ) {
    throw new Error(
      "App Store screenshot upload requires the exact app, iOS version, localization, token, and positive poll attempts"
    );
  }
  // use the shared authenticated api transport
  const request = (path, method, body) =>
    requestAppStoreConnect({ body, fetchImplementation, method, path, token });
  const [library, refData] = await Promise.all([
    request(`/v1/apps/${encodeURIComponent(appId)}/assetLibrary`),
    request(
      `/v1/appAssetLibraryRefData?${new URLSearchParams({ "filter[features]": SURFACE })}`
    )
  ]);
  const libraryId = library?.data?.id;
  // require the target app's asset library
  if (!libraryId)
    throw new Error(
      "App Store Connect did not return an asset library for the app"
    );
  const groups = Object.entries(byProfile).map(([profile, images]) =>
    selectGroup(refData?.data?.[0]?.attributes, profile, images)
  );
  // ensure profiles resolve to distinct supported groups
  if (new Set(groups.map(({ group }) => group)).size !== groups.length) {
    throw new Error(
      "App Store Connect returned the same placement group for multiple profiles"
    );
  }
  const prepared = [];
  // complete apple processing for all sets before changing placements
  for (const group of groups) {
    const imageIds = [];
    // reserve and verify every screenshot in recipe order
    for (const image of group.images) {
      imageIds.push(
        await prepareImage({
          request,
          fetchImplementation,
          libraryId,
          image,
          specId: group.specId,
          pollAttempts,
          waitImplementation
        })
      );
    }
    // reject duplicate apple ids even when local hashes are distinct
    if (new Set(imageIds).size !== imageIds.length) {
      throw new Error(
        `App Store returned duplicate image IDs for ${group.profile}`
      );
    }
    prepared.push({ ...group, imageIds });
  }
  const progress = new Map();
  // retain profile snapshots for interrupted runs
  const reportProgress = async (profileProgress) => {
    progress.set(profileProgress.profile, profileProgress);
    await onProgress?.([...progress.values()]);
  };
  const verified = [];
  // recheck each independently ordered native set at its placement boundary
  for (const group of prepared) {
    // staging images can outlast the original draft and localization read
    try {
      const current = await updateAppStoreDescription({
        apply: false,
        bundleId,
        versionName,
        locale: "en-US",
        token,
        fetchImplementation
      });
      // reject a replaced app, draft or localization instead of following it
      if (
        current.appId !== appId ||
        current.versionId !== versionId ||
        current.localizationId !== localizationId
      ) {
        throw new Error(
          `App Store draft or en-US localization changed for version ${versionName}`
        );
      }
    } catch (error) {
      await reportProgress({
        profile: group.profile,
        placementGroup: group.group,
        phase: "blocked",
        appId,
        versionId,
        localizationId,
        desiredImageIds: group.imageIds,
        error: error instanceof Error ? error.message : String(error)
      });
      throw error;
    }
    verified.push(
      await placeImages({
        ...group,
        request,
        localizationId,
        reportProgress,
        pollAttempts,
        waitImplementation
      })
    );
  }
  return verified;
};

// inventory every inherited display group without changing its placements
export const inspectAppStorePlacements = async ({
  localizationId,
  token,
  fetchImplementation = globalThis.fetch
}) => {
  // retain authentication on the app store api collection
  const request = (path) =>
    requestAppStoreConnect({ path, token, fetchImplementation });
  const placements = await listResources(
    request,
    `/v1/appStoreVersionLocalizations/${encodeURIComponent(localizationId)}/placements`,
    { sort: "placementGroupPosition" }
  );
  return placements.map(({ id, attributes, relationships }) => ({
    id,
    placementGroup: attributes?.placementGroup,
    placementType: attributes?.placementType,
    state: attributes?.state,
    imageId: relationships?.image?.data?.id
  }));
};
