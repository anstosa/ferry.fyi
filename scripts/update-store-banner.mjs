#!/usr/bin/env node

import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import process from "node:process";
import { setTimeout } from "node:timers/promises";
import { pathToFileURL, URL, URLSearchParams } from "node:url";

import {
  createAppStoreConnectTokenProvider,
  findAppStoreApp,
  requestAppStoreConnect,
  updateAppStoreDescription
} from "./update-app-store-description.mjs";

// use the same pinned decoder as the compositor
const require = createRequire(import.meta.url);
const sharp = createRequire(require.resolve("favicons"))("sharp");
const locale = "en-US";
const app = "fyi.ferry";
const edits = `/androidpublisher/v3/applications/${app}/edits`;
const appleSlots = [
  "PRODUCT_PAGE_HEADER_ASSET",
  "APP_STORE_SEARCH_RESULTS_ASSET"
];
const slots = {
  "google-play": {
    path: "store-metadata/google/en-US/images/featureGraphic.jpg",
    width: 1024,
    height: 500,
    format: "jpeg"
  },
  apple: {
    path: "store-metadata/apple/en-US/creative-assets/banner.png",
    width: 5244,
    height: 2950,
    format: "png"
  }
};

// decode the actual artwork before loading any credentials
export async function readBanner(platform, root = ".") {
  assert(Object.hasOwn(slots, platform), "Choose google-play or apple");
  const target = slots[platform];
  const bytes = await readFile(resolve(root, target.path));
  // enforce the play upload limit locally
  if (platform === "google-play")
    assert(bytes.length < 8_000_000, "Play feature graphic exceeds 8 MB");
  const image = sharp(bytes, { failOn: "warning" });
  const info = await image.metadata();
  assert(
    info.format === target.format &&
      info.width === target.width &&
      info.height === target.height &&
      info.channels === 3 &&
      !info.hasAlpha &&
      (!info.orientation || info.orientation === 1) &&
      (info.pages ?? 1) === 1,
    `Expected an opaque ${target.width}x${target.height} RGB ${target.format} at ${target.path}`
  );
  await image.stats();
  const sha256 = createHash("sha256").update(bytes).digest("hex");
  return { ...target, bytes, sha256 };
}

// isolate one edit and discard it on failure or after readback
async function withEdit(request, operation) {
  const { id } = await request("POST", edits, {});
  assert(id, "Play did not return an edit ID");
  const edit = `${edits}/${encodeURIComponent(id)}`;
  let committed = false;
  // preserve any ongoing review
  const commit = async () => {
    await request(
      "POST",
      `${edit}:commit?changesNotSentForReview=true&changesInReviewBehavior=ERROR_IF_IN_REVIEW`
    );
    committed = true;
  };
  try {
    return await operation(edit, commit);
  } finally {
    // close only the edit opened by this operation
    if (!committed) await request("DELETE", edit);
  }
}

// snapshot all listing fields, tracks and ordered screenshot hashes
async function playState(request, edit) {
  const [{ listings }, { tracks }] = await Promise.all([
    request("GET", `${edit}/listings`),
    request("GET", `${edit}/tracks`)
  ]);
  assert(
    Array.isArray(tracks) &&
      listings?.filter(({ language }) => language === locale).length === 1,
    "Missing tracks or exact Play listing"
  );
  const screenshots = {};
  // compare every locale's native screenshot slots without signed urls
  for (const { language } of listings) {
    const listing = `${edit}/listings/${encodeURIComponent(language)}`;
    const types = [
      "phoneScreenshots",
      "sevenInchScreenshots",
      "tenInchScreenshots",
      "wearScreenshots",
      "tvScreenshots"
    ];
    // retain other locales' graphics as a scope check
    if (language !== locale) types.push("featureGraphic");
    // preserve image order within each slot
    for (const type of types) {
      const { images = [] } = await request("GET", `${listing}/${type}`);
      screenshots[`${language}/${type}`] = images.map(({ sha256 }) =>
        sha256.toLowerCase()
      );
    }
  }
  const { images = [] } = await request(
    "GET",
    `${edit}/listings/${locale}/featureGraphic`
  );
  const listingByLocale = Object.fromEntries(
    listings.map((entry) => [entry.language, entry])
  );
  const tracksByName = Object.fromEntries(
    tracks.map((track) => [track.track, track])
  );
  return {
    preserved: { listingByLocale, tracksByName, screenshots },
    hashes: images.map(({ sha256 }) => sha256.toLowerCase())
  };
}

// require both the graphic and every protected field to match
function verifyPlay(snapshot, before, sha256) {
  assert.deepStrictEqual(
    snapshot.hashes,
    [sha256],
    "Play feature graphic hash mismatch"
  );
  assert.deepStrictEqual(
    snapshot.preserved,
    before.preserved,
    "Play listing, release track or screenshot changed"
  );
}

// replace only the english feature graphic in a validated edit
export async function updatePlayBanner({ request, image, report }) {
  const before = await withEdit(request, async (edit, commit) => {
    const prior = await playState(request, edit);
    report.before = prior.hashes;
    // skip an already matching listing
    if (prior.hashes.length === 1 && prior.hashes[0] === image.sha256)
      return prior;
    const path = `${edit}/listings/${locale}/featureGraphic`;
    // remove only the prior graphic in this uncommitted edit
    if (prior.hashes.length) await request("DELETE", path);
    await request("POST", `/upload${path}?uploadType=media`, image.bytes);
    const staged = await playState(request, edit);
    report.staged = staged.hashes;
    verifyPlay(staged, prior, image.sha256);
    await request("POST", `${edit}:validate`);
    await commit();
    report.status = "committed";
    return prior;
  });
  // confirm the committed edit through a fresh snapshot
  await withEdit(request, async (edit) => {
    const after = await playState(request, edit);
    report.after = after.hashes;
    verifyPlay(after, before, image.sha256);
    report.status = "verified";
  });
}

// retain only recognizable publisher diagnostics, never request or credential data
export function playErrorDetail(payload) {
  const error = payload?.error;
  const fields = [];
  // accept short provider codes from the structured error only
  for (const code of [
    error?.status,
    ...(Array.isArray(error?.details)
      ? error.details.map((entry) => entry?.reason)
      : [])
  ]) {
    // discard arbitrary metadata or unexpected code shapes
    if (typeof code === "string" && /^[A-Z][A-Z0-9_]{1,63}$/.test(code))
      fields.push(code);
  }
  const message = error?.message;
  // reject echoed headers, tokens, urls, multiline data and serialized bodies
  if (
    typeof message === "string" &&
    /^[\x20-\x7e]{1,512}$/.test(message) &&
    !/authorization|bearer|token|credential|private[_ -]?key|password|secret|cookie|signed|https?:|[{}@=\\]|[a-z0-9_-]{32,}/i.test(
      message
    )
  ) {
    fields.push(message);
  }
  return fields.length ? `: ${fields.join(" / ")}` : "";
}

// send account credentials only to the publisher
async function playRequest() {
  const { GoogleAuth } = await import("google-auth-library");
  const auth = new GoogleAuth({
    credentials: JSON.parse(process.env.PLAY_SERVICE_ACCOUNT_JSON),
    scopes: ["https://www.googleapis.com/auth/androidpublisher"]
  });
  const client = await auth.getClient();
  // keep account and response details out of logs
  return async (method, path, data) => {
    const url = `https://androidpublisher.googleapis.com${path}`;
    const headers = new globalThis.Headers(await client.getRequestHeaders(url));
    const media = Buffer.isBuffer(data);
    headers.set("Content-Type", media ? "image/jpeg" : "application/json");
    const response = await globalThis.fetch(url, {
      method,
      headers,
      body: media ? data : JSON.stringify(data),
      redirect: "error",
      signal: globalThis.AbortSignal.timeout(60_000)
    });
    // expose only safe error fields through the existing assertion report
    if (!response.ok) {
      const detail = playErrorDetail(await response.json().catch(() => null));
      assert.fail(
        `Play ${method} ${path.split("?")[0]} failed with HTTP ${response.status}${detail}`
      );
    }
    return response.status === 204 ? {} : response.json();
  };
}

// resolve one universal png spec accepted by both creative placements
export function appleTargets(catalog, image) {
  const { width, height, bytes } = image;
  const specs = catalog.imageSpecs.filter(
    ({ universalAsset, dimensions, fileExtensions, maxFileSize }) =>
      universalAsset &&
      dimensions.minWidth <= width &&
      dimensions.maxWidth >= width &&
      dimensions.minHeight <= height &&
      dimensions.maxHeight >= height &&
      fileExtensions.some((ext) => /^\.?png$/i.test(ext)) &&
      bytes.length <= maxFileSize
  );
  const policies = catalog.features.find(
    ({ featureId }) => featureId === "APP_STORE_VERSIONS"
  )?.placementPolicies;
  // require one supported group per placement in the target version
  const targets = appleSlots.map((placementType) => {
    const type = catalog.placementTypes.find(
      ({ placementTypeId }) => placementTypeId === placementType
    );
    const policy = policies?.find(
      (entry) => entry.placementType === placementType
    );
    assert(
      type?.acceptsAssetCategories.includes("CREATIVE_ASSETS") && policy,
      `Unsupported Apple placement ${placementType}`
    );
    // intersect the catalog mappings with the draft placement policy
    const matches = type.specMappings.flatMap(
      ({ placementGroupId, specs: ids }) => {
        const allowed = policy.groupLimits.some(
          ({ groupIds, maxCount }) =>
            groupIds.includes(placementGroupId) && maxCount > 0
        );
        return specs
          .filter(({ specId }) => allowed && ids.includes(specId))
          .map(({ specId }) => ({
            placementType,
            placementGroup: placementGroupId,
            specId
          }));
      }
    );
    assert(
      matches.length === 1 && matches[0].placementGroup,
      `Missing or ambiguous Apple group for ${placementType}`
    );
    return matches[0];
  });
  assert(
    targets[0].specId === targets[1].specId,
    "Apple requires one shared universal specification"
  );
  return targets;
}

// validate every signed range before transferring any bytes
async function uploadAppleParts(operations, bytes, transfer) {
  const parts = [...operations].sort((a, b) => a.offset - b.offset);
  let offset = 0;
  // reject noncontiguous operations
  for (const part of parts) {
    assert(
      part.method === "PUT" &&
        new URL(part.url).protocol === "https:" &&
        part.offset === offset &&
        Number.isSafeInteger(part.length) &&
        part.length > 0,
      "Invalid Apple upload range"
    );
    offset += part.length;
  }
  assert(offset === bytes.length, "Incomplete Apple upload ranges");
  // send only apple's part headers to each signed url
  for (const { url, offset, length, requestHeaders } of parts) {
    const response = await transfer(url, {
      method: "PUT",
      headers: Object.fromEntries(
        requestHeaders.map(({ name, value }) => [name, value])
      ),
      body: bytes.subarray(offset, offset + length),
      redirect: "error",
      signal: globalThis.AbortSignal.timeout(90_000)
    });
    assert(
      response.ok,
      `Apple binary upload failed with HTTP ${response.status}`
    );
  }
}

// upload once and retain the library resource on a blocked placement
async function appleImage({
  request,
  image,
  libraryId,
  transfer,
  wait,
  report,
  specId
}) {
  const referenceName = `ferry-fyi-banner-${image.sha256}`;
  const type = "appAssetLibraryImages";
  const params = new URLSearchParams({
    "filter[referenceName]": referenceName,
    "filter[category]": "CREATIVE_ASSETS"
  });
  const found = await request(
    `/v1/appAssetLibraries/${encodeURIComponent(libraryId)}/images?${params}`
  );
  assert(
    !found.links?.next && found.data.length <= 1,
    "Ambiguous Apple creative asset"
  );
  let resource = found.data[0];
  // reserve only when this exact image is absent
  if (!resource) {
    resource = (
      await request(`/v1/${type}`, "POST", {
        data: {
          type,
          attributes: {
            fileName: "banner.png",
            fileSize: image.bytes.length,
            category: "CREATIVE_ASSETS",
            referenceName
          },
          relationships: {
            assetLibrary: {
              data: { type: "appAssetLibraries", id: libraryId }
            }
          }
        }
      })
    ).data;
  }
  assert(
    resource?.id &&
      resource.attributes.referenceName === referenceName &&
      resource.attributes.category === "CREATIVE_ASSETS" &&
      resource.attributes.fileSize === image.bytes.length,
    "Unexpected Apple creative asset reservation"
  );
  report.imageId = resource.id;
  const path = `/v1/${type}/${encodeURIComponent(resource.id)}`;
  // resume a reservation with its current signed operations
  if (resource.attributes.state === "AWAITING_UPLOAD") {
    resource = (await request(path)).data;
    await uploadAppleParts(
      resource.attributes.uploadOperations,
      image.bytes,
      transfer
    );
    await request(path, "PATCH", {
      data: { type, id: resource.id, attributes: { uploaded: true } }
    });
  }
  // wait for processing and confirm the exact asset
  for (let attempt = 0; attempt < 60; attempt++) {
    const { attributes } = (await request(path)).data;
    report.assetState = attributes.state;
    // wait only on apple processing
    if (["UPLOAD_COMPLETE", "AWAITING_UPLOAD"].includes(attributes.state)) {
      await wait(2000);
      continue;
    }
    assert(
      ["PREPARE_FOR_SUBMISSION", "APPROVED", "COMPLETE"].includes(
        attributes.state
      ) &&
        attributes.referenceName === referenceName &&
        attributes.category === "CREATIVE_ASSETS" &&
        attributes.fileSize === image.bytes.length &&
        attributes.specId === specId &&
        attributes.imageAsset?.width === image.width &&
        attributes.imageAsset?.height === image.height,
      "Apple creative asset processing or verification failed"
    );
    return resource.id;
  }
  throw new Error("Apple creative asset processing timed out");
}

// read the exact creative placement for the selected localization
async function readPlacement(request, localizationId, target) {
  const query = new URLSearchParams({
    "filter[placementType]": target.placementType,
    "filter[placementGroup]": target.placementGroup,
    include: "image"
  });
  const result = await request(
    `/v1/appStoreVersionLocalizations/${encodeURIComponent(localizationId)}/placements?${query}`
  );
  assert(
    !result.links?.next && result.data.length <= 1,
    "Ambiguous Apple banner placement"
  );
  const placement = result.data[0];
  // reject unrelated placements or missing image references
  if (placement) {
    assert(
      placement.id &&
        placement.attributes.placementType === target.placementType &&
        placement.attributes.placementGroup === target.placementGroup &&
        placement.relationships?.image?.data?.id,
      "Unexpected Apple banner placement"
    );
    return {
      id: placement.id,
      imageId: placement.relationships.image.data.id,
      state: placement.attributes.state,
      hasIssues: Object.keys(placement.attributes.stateDetails ?? {}).length > 0
    };
  }
  return null;
}

// inspect existing versions or target the exact requested editable draft
export async function updateAppleBanner({
  image,
  versionName,
  token,
  report,
  transfer = globalThis.fetch,
  wait = setTimeout,
  inspect = false
}) {
  // bind authenticated calls to the existing apple transport
  const request = (path, method, body) =>
    requestAppStoreConnect({
      path,
      method,
      body,
      token,
      fetchImplementation: transfer
    });
  const { id: appId } = await findAppStoreApp(request, app);
  report.appId = appId;
  const versions = await request(
    `/v1/apps/${encodeURIComponent(appId)}/appStoreVersions?filter[platform]=IOS&limit=200`
  );
  assert(!versions.links?.next, "Incomplete Apple version inventory");
  report.versions = versions.data.map(({ id, attributes }) => ({
    id,
    version: attributes.versionString,
    state: attributes.appVersionState ?? attributes.appStoreState
  }));
  let localizationId;
  // use only the shared read-only lookup for a named existing draft
  if (versionName) {
    assert(
      /^\d+\.\d+(?:\.\d+)?$/.test(versionName),
      "An exact editable iOS version is required"
    );
    const draft = await updateAppStoreDescription({
      apply: false,
      bundleId: app,
      locale,
      token,
      versionName,
      fetchImplementation: transfer
    });
    assert(
      draft.appId === appId && draft.localizationId,
      "Missing en-US iOS draft localization"
    );
    localizationId = draft.localizationId;
    Object.assign(report, draft, { versionName });
  }
  const library = await request(
    `/v1/apps/${encodeURIComponent(appId)}/assetLibrary`
  );
  const catalog = await request(
    "/v1/appAssetLibraryRefData?filter[features]=APP_STORE_VERSIONS"
  );
  assert(
    library.data?.id && catalog.data?.length === 1,
    "Missing Apple library or placement specifications"
  );
  const targets = appleTargets(catalog.data[0].attributes, image);
  report.targets = targets;
  report.placements = {};
  // record both requested wells for an exact draft
  for (const target of targets) {
    report.placements[target.placementType] = localizationId
      ? await readPlacement(request, localizationId, target)
      : "pending version selection";
  }
  // keep inventory mode read only
  if (inspect) {
    report.status = "inspected";
    return;
  }
  const imageId = await appleImage({
    request,
    image,
    libraryId: library.data.id,
    transfer,
    wait,
    report,
    specId: targets[0].specId
  });
  report.status = "library-verified";
  // allow a library-only upload without choosing a version
  if (!localizationId) return;
  // preflight both wells before writing either one
  for (const target of targets) {
    const existing = await readPlacement(request, localizationId, target);
    report.placements[target.placementType] = existing;
    assert(
      !existing || existing.imageId === imageId,
      "Occupied Apple creative placement requires replacement in App Store Connect"
    );
  }
  // attach the processed library image only to missing slots
  for (const { placementType, placementGroup } of targets) {
    // reuse matching placements on retries
    if (report.placements[placementType]) continue;
    const { data } = await request("/v1/appAssetLibraryPlacements", "POST", {
      data: {
        type: "appAssetLibraryPlacements",
        attributes: { placementType, placementGroup },
        relationships: {
          image: { data: { type: "appAssetLibraryImages", id: imageId } },
          appStoreVersionLocalization: {
            data: { type: "appStoreVersionLocalizations", id: localizationId }
          }
        }
      }
    });
    assert(data?.id, `Apple did not create ${placementType}`);
    report.placements[placementType] = {
      id: data.id,
      imageId,
      state: data.attributes?.state
    };
  }
  // confirm both slots independently through the scoped localization
  for (const target of targets) {
    const placementType = target.placementType;
    // wait for each placement to be ready in this draft
    for (let attempt = 0; attempt < 30; attempt++) {
      const actual = await readPlacement(request, localizationId, target);
      assert(
        actual?.id === report.placements[placementType].id &&
          actual.imageId === imageId,
        `Apple ${placementType} image mismatch`
      );
      report.placements[placementType] = actual;
      // poll only while apple is processing
      if (actual.state !== "ASSET_PROCESSING") break;
      await wait(2000);
    }
    const placement = report.placements[placementType];
    assert(
      !placement.hasIssues &&
        ["PARENT_PREPARE_FOR_SUBMISSION", "ACTIVE"].includes(placement.state),
      `Apple ${placementType} is not ready in this draft`
    );
  }
  report.status = "draft-verified";
}

// persist a sanitized audit even when a provider rejects a change
async function main() {
  const platform = process.env.STORE_BANNER_PLATFORM;
  const versionName = process.env.APP_STORE_VERSION?.trim();
  const mode = process.argv[2] ?? "--check";
  const report = { platform, locale, app, mode, status: "checking" };
  const output = "test-results/store-banner/report.json";
  await mkdir("test-results/store-banner", { recursive: true });
  try {
    assert(
      process.argv.length <= 3 &&
        ["--check", "--inspect", "--apply"].includes(mode),
      "Use --check, --inspect or --apply"
    );
    const image = await readBanner(platform);
    const { bytes, ...receipt } = image;
    report.asset = { ...receipt, size: bytes.length };
    report.status = "checked";
    // allow offline validation without credentials
    if (mode !== "--check" && platform === "apple") {
      const token = createAppStoreConnectTokenProvider({
        issuerId: process.env.APP_STORE_CONNECT_ISSUER_ID,
        keyId: process.env.APP_STORE_CONNECT_API_KEY_ID,
        privateKey: Buffer.from(
          process.env.APP_STORE_CONNECT_API_KEY_BASE64,
          "base64"
        ).toString("utf8")
      });
      await updateAppleBanner({
        image,
        versionName,
        token,
        report,
        inspect: mode === "--inspect"
      });
    } else if (mode === "--apply") {
      // authenticate only for an explicit play edit
      await updatePlayBanner({ image, request: await playRequest(), report });
    } else {
      // prevent a misleading read-only inspection claim
      assert(mode === "--check", "Use --check for Play validation");
    }
    process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
  } catch (error) {
    report.failed = true;
    report.error =
      error.code === "ERR_ASSERTION"
        ? error.message.split("\n")[0]
        : error.code === "ENOENT"
          ? `Missing banner file: ${slots[platform].path}`
          : `Banner operation failed at ${report.status}${error.status ? " (HTTP " + error.status + ")" : ""}`;
    throw new Error(report.error);
  } finally {
    await writeFile(output, JSON.stringify(report, null, 2) + "\n");
  }
}

// run only from the command line
if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href
) {
  main().catch((error) => {
    process.stderr.write(error.message + "\n");
    process.exitCode = 1;
  });
}
