#!/usr/bin/env node

import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { resolve } from "node:path";
import process from "node:process";
import { pathToFileURL } from "node:url";
import { isDeepStrictEqual } from "node:util";

const origin = "https://androidpublisher.googleapis.com";
const packageName = "fyi.ferry";
const locale = "en-US";
const edits = "/androidpublisher/v3/applications/fyi.ferry/edits";
const types = ["phoneScreenshots", "sevenInchScreenshots", "tenInchScreenshots"];
const shots = [
  "01-schedule",
  "02-map",
  "03-cameras",
  "04-fares",
  "05-bulletins",
  "06-terminal"
];

// stop on invalid input or unexpected provider state
const requireCondition = (condition, message) => {
  // explain the failed contract
  if (!condition) throw new Error(message);
};

// verify approved copy and native exports before opening an edit
export async function readPlayMetadata(directory, version) {
  requireCondition(/^\d+(?:\.\d+)+$/.test(version), "PLAY_VERSION must name an exact release version");
  const [description, whatsNew, manifestText] = await Promise.all([
    readFile(resolve(directory, locale, "full-description.txt"), "utf8"),
    readFile(resolve(directory, locale, "release-notes", `${version}.txt`), "utf8"),
    readFile(resolve(directory, "screenshot-manifest.json"), "utf8")
  ]);
  const fullDescription = description.trim();
  const releaseNotes = whatsNew.trim();
  requireCondition(fullDescription && [...fullDescription].length <= 4000, "Play description must be 1–4000 characters");
  requireCondition(releaseNotes && [...releaseNotes].length <= 500, "Play release notes must be 1–500 characters");

  const manifest = JSON.parse(manifestText);
  requireCondition(
    manifest.packageName === packageName && manifest.locale === locale && /^[a-f0-9]{40}$/.test(manifest.sourceRef),
    "Screenshot manifest must identify Ferry FYI, en-US, and the native build source"
  );
  requireCondition(manifest.images?.length === types.length * shots.length, "Expected 18 screenshot receipts");

  const screenshots = {};
  // validate each slot separately
  for (const type of types) {
    screenshots[type] = [];
    // load each scene in store display order
    for (const shot of shots) {
      const path = `${locale}/images/${type}/${shot}.jpg`;
      // require exactly one receipt for this slot and scene
      const matches = manifest.images.filter((entry) => entry.imageType === type && entry.shot === shot);
      requireCondition(matches.length === 1 && matches[0].path === path, `Missing or ambiguous screenshot receipt: ${path}`);
      const { sha256, width, height } = matches[0];
      requireCondition(
        Number.isInteger(width) && Number.isInteger(height) && width >= 320 && height <= 3840 && height > width && height / width <= 2.3,
        `Invalid Play portrait dimensions: ${path}`
      );
      const data = await readFile(resolve(directory, path));
      requireCondition(
        data.length <= 8_000_000 && data.subarray(0, 3).equals(Buffer.from([0xff, 0xd8, 0xff])),
        `Expected a JPEG below 8 MB: ${path}`
      );
      requireCondition(createHash("sha256").update(data).digest("hex") === sha256, `Screenshot hash mismatch: ${path}`);
      screenshots[type].push({ data, sha256 });
    }
  }

  return { fullDescription, releaseNotes, screenshots, sourceRef: manifest.sourceRef, version };
}

// read the listing, all tracks and requested screenshots within one edit
async function readState(request, edit) {
  const listingPath = `${edit}/listings/${locale}`;
  const [listing, { tracks }, ...lists] = await Promise.all([
    request("GET", listingPath),
    request("GET", `${edit}/tracks`),
    // keep slot ordering for image verification
    ...types.map((type) => request("GET", `${listingPath}/${type}`))
  ]);
  const images = Object.fromEntries(
    // preserve the order reported for each slot
    types.map((type, index) => [type, lists[index].images ?? []])
  );
  return { listing, tracks, images };
}

// compare track contents independently of the ordering returned by play
const tracksByName = (tracks) => Object.fromEntries(
  // retain all release records for each track
  tracks.map((track) => [track.track, track])
);

// replace only the english notes on the exact completed internal release
function withReleaseNotes(tracks, version, text) {
  const internal = tracksByName(tracks).internal;
  // match the exact release name
  const matches = internal?.releases?.filter((release) => release.name === version) ?? [];
  requireCondition(matches.length === 1, `Expected exactly one existing internal release named ${version}`);
  const release = matches[0];
  requireCondition(release.status === "completed" && release.versionCodes?.length, `Internal release ${version} is not completed`);
  // retain every other language
  const releaseNotes = (release.releaseNotes ?? []).filter((note) => note.language !== locale);
  releaseNotes.push({ language: locale, text });
  return {
    ...internal,
    // retain every other internal release
    releases: internal.releases.map((entry) => entry === release ? { ...release, releaseNotes } : entry)
  };
}

// verify the copy and exact ordered image hashes
function verifyState(state, expected, screenshots) {
  requireCondition(isDeepStrictEqual(state.listing, expected.listing), "Google Play listing differs from the requested update");
  requireCondition(isDeepStrictEqual(tracksByName(state.tracks), expected.tracks), "Google Play tracks differ from the requested release notes update");
  // reject missing, reordered or changed native images
  for (const type of types) {
    // compare hashes in display order
    const expectedHashes = screenshots[type].map((image) => image.sha256);
    // accept either casing of the provider hash
    const actualHashes = state.images[type].map((image) => image.sha256?.toLowerCase());
    requireCondition(isDeepStrictEqual(actualHashes, expectedHashes), `Google Play screenshot hashes/order differ for ${type}`);
  }
}

// open and clean up only this operation's edit
async function withEdit(request, operation) {
  const { id } = await request("POST", edits, {});
  requireCondition(typeof id === "string" && id.length > 0, "Google Play did not return an edit ID");
  const edit = `${edits}/${encodeURIComponent(id)}`;
  let committed = false;
  // acknowledge the exact edit before any subsequent readback
  const commit = async (submitForReview) => {
    // omit the save-only flag for automatic review
    const saveOnly = submitForReview === true ? "" : "changesNotSentForReview=true&";
    const result = await request("POST", `${edit}:commit?${saveOnly}changesInReviewBehavior=ERROR_IF_IN_REVIEW`);
    committed = true;
    return result;
  };

  try {
    return await operation(edit, commit);
  } finally {
    // discard only our edit when the operation did not commit
    if (!committed) {
      try {
        await request("DELETE", edit);
      } catch {
        console.error("Could not close the uncommitted Google Play edit. Check its status before retrying.");
      }
    }
  }
}

// stage one atomic metadata edit and verify the committed state
export async function updatePlayMetadata({
  metadata,
  request,
  record,
  includeReleaseNotes = true,
  submitForReview = false
}) {
  // stage all proposed changes inside the same edit
  const expected = await withEdit(request, async (edit, commit) => {
    const before = await readState(request, edit);
    const updatedInternal = withReleaseNotes(before.tracks, metadata.version, metadata.releaseNotes);
    // retain every track for a listing-only update
    const internal = includeReleaseNotes ? updatedInternal : tracksByName(before.tracks).internal;
    const listing = { ...before.listing, fullDescription: metadata.fullDescription };
    const intended = { listing, tracks: { ...tracksByName(before.tracks), internal } };
    await record("before", before);
    const listingPath = `${edit}/listings/${locale}`;
    await request("PATCH", listingPath, { fullDescription: metadata.fullDescription });
    // isolate listing permissions when release notes cannot be changed
    if (includeReleaseNotes) {
      await request("PUT", `${edit}/tracks/internal`, internal);
    }

    // replace the selected screenshot slots inside the uncommitted edit
    for (const type of types) {
      await request("DELETE", `${listingPath}/${type}`);
      // upload in store display order
      for (const { data } of metadata.screenshots[type]) {
        await request("POST", `/upload${listingPath}/${type}?uploadType=media`, data);
      }
    }

    const staged = await readState(request, edit);
    await record("staged", staged);
    verifyState(staged, intended, metadata.screenshots);
    await request("POST", `${edit}:validate`);
    await record("commit", await commit(submitForReview));
    return intended;
  });

  try {
    // reopen a fresh read-only snapshot to confirm the accepted edit
    await withEdit(request, async (edit) => {
      const after = await readState(request, edit);
      await record("after", after);
      verifyState(after, expected, metadata.screenshots);
    });
  } catch (error) {
    throw new Error(`Google Play accepted the metadata commit. Readback failed: ${error.message}`);
  }
  return expected.tracks.internal;
}

// authenticate with the configured play publishing account
async function createPlayRequest() {
  const rawCredentials = process.env.PLAY_SERVICE_ACCOUNT_JSON;
  requireCondition(rawCredentials?.trim(), "PLAY_SERVICE_ACCOUNT_JSON is required");
  const { GoogleAuth } = await import("google-auth-library");
  let client;
  try {
    client = await new GoogleAuth({
      credentials: JSON.parse(rawCredentials),
      scopes: ["https://www.googleapis.com/auth/androidpublisher"]
    }).getClient();
  } catch {
    throw new Error("Could not initialize the configured Google Play service account");
  }

  // pass authentication only to the fixed google publisher origin
  return async (method, path, data) => {
    const url = `${origin}${path}`;
    let headers;
    try {
      headers = new Headers(await client.getRequestHeaders(url));
    } catch {
      throw new Error("Could not authenticate the configured Google Play service account");
    }
    const media = Buffer.isBuffer(data);
    headers.set("Content-Type", media ? "image/jpeg" : "application/json");
    const body = media || data === undefined ? data : JSON.stringify(data);
    const response = await fetch(url, {
      method,
      headers,
      body,
      redirect: "error",
      signal: AbortSignal.timeout(60_000)
    });
    const responseText = await response.text();
    const result = responseText ? JSON.parse(responseText) : {};
    // report provider errors without dumping requests or credentials
    if (!response.ok) {
      // include structured review or permission errors when available
      const reason = result.error?.details?.find((detail) => detail.reason)?.reason;
      const detail = reason ? ` (${reason})` : "";
      throw new Error(`Google Play ${method} ${path.split("?")[0]} returned HTTP ${response.status}${detail}: ${result.error?.message ?? response.statusText}`);
    }
    return result;
  };
}

// validate local assets before the requested publish operation
async function main() {
  const reviewSetting = process.env.PLAY_SUBMIT_FOR_REVIEW ?? "false";
  requireCondition(["true", "false"].includes(reviewSetting), "PLAY_SUBMIT_FOR_REVIEW must be true or false");
  const metadata = await readPlayMetadata("store-metadata/google", process.env.PLAY_VERSION ?? "");
  console.log(`Validated Google Play ${metadata.version} copy and 18 native screenshots from ${metadata.sourceRef}`);
  // allow validation without credentials
  if (process.argv[2] === "--check") return;
  requireCondition(process.argv.length === 2, "Usage: update-play-store-metadata.mjs [--check]");
  const output = process.env.PLAY_METADATA_OUTPUT_DIR;
  requireCondition(output?.trim(), "PLAY_METADATA_OUTPUT_DIR is required");
  await mkdir(output, { recursive: true });
  // retain before and after state plus the commit acknowledgement
  const record = async (label, state) => {
    await writeFile(resolve(output, `${label}.json`), `${JSON.stringify(state, null, 2)}\n`);
  };
  const request = await createPlayRequest();
  const notesSetting = process.env.PLAY_UPDATE_RELEASE_NOTES ?? "true";
  requireCondition(["true", "false"].includes(notesSetting), "PLAY_UPDATE_RELEASE_NOTES must be true or false");
  const includeReleaseNotes = notesSetting === "true";
  await updatePlayMetadata({
    metadata,
    request,
    record,
    includeReleaseNotes,
    submitForReview: reviewSetting === "true"
  });
  // report only the metadata scope confirmed by readback
  const scope = includeReleaseNotes ? "internal release notes, English description, and 18 screenshots" : "English description and 18 screenshots; release notes and all tracks unchanged";
  console.log(`Google Play API readback confirmed ${metadata.version} ${scope}. Check Publishing overview for review and publication status.`);
}

// invoke only when executed as a script
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  // report concise execution failure
  main().catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
