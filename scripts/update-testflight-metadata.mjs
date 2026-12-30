import { setTimeout as wait } from "node:timers/promises";
import { URLSearchParams } from "node:url";

import { requestAppStoreConnect } from "./update-app-store-description.mjs";

const DISTRIBUTION_STATES = new Set([
  "READY_FOR_BETA_TESTING",
  "IN_BETA_TESTING"
]);

const COMPLIANCE_STATES = new Set([
  "MISSING_EXPORT_COMPLIANCE",
  "IN_EXPORT_COMPLIANCE_REVIEW"
]);

// require a complete api collection
const readCollection = (payload, label) => {
  // reject missing or incomplete results
  if (!Array.isArray(payload?.data) || payload.links?.next) {
    throw new Error(
      `App Store Connect returned an incomplete ${label} collection`
    );
  }
  return payload.data;
};

// match included resources by their relationship
const related = (payload, resource, relationship, type) => {
  const id = resource.relationships?.[relationship]?.data?.id;
  return payload.included?.find((item) => item.type === type && item.id === id);
};

// resolve one ios build and its testflight state
const readBuild = async (request, path, buildNumber, versionName) => {
  const payload = await request({ path });
  const builds = readCollection(payload, "build");
  const [build] = builds;
  // the exact build may still be processing
  if (!build) return null;

  const release = related(
    payload,
    build,
    "preReleaseVersion",
    "preReleaseVersions"
  );
  // reject ambiguous or mismatched build identities
  if (
    builds.length !== 1 ||
    !build.id ||
    build.attributes?.version !== buildNumber ||
    release?.attributes?.version !== versionName ||
    release?.attributes?.platform !== "IOS"
  ) {
    throw new Error(
      `Could not verify exact iOS build ${versionName} (${buildNumber})`
    );
  }

  const processingState = build.attributes.processingState;
  const detail = related(payload, build, "buildBetaDetail", "buildBetaDetails");
  const internalBuildState = detail?.attributes?.internalBuildState;
  // stop on terminal processing or availability errors
  if (
    build.attributes.expired ||
    ["FAILED", "INVALID"].includes(processingState) ||
    ["EXPIRED", "PROCESSING_EXCEPTION"].includes(internalBuildState)
  ) {
    throw new Error(
      `iOS ${versionName} (${buildNumber}) is expired or failed processing: ${build.attributes.expired ? "EXPIRED" : (internalBuildState ?? processingState)}`
    );
  }

  return {
    id: build.id,
    processingState,
    internalBuildState,
    groupIds: new Set(
      build.relationships?.betaGroups?.data?.map(({ id }) => id)
    )
  };
};

// write and independently read back the requested localization
const updateWhatToTest = async (request, buildId, locale, whatsNew) => {
  const type = "betaBuildLocalizations";
  const query = new URLSearchParams({
    "filter[build]": buildId,
    "filter[locale]": locale
  });
  const path = `/v1/${type}?${query}`;
  // resolve a single matching localization
  const getLocalization = async () => {
    const values = readCollection(
      await request({ path }),
      "beta build localization"
    );
    const [localization] = values;
    // require the exact locale in returned metadata
    if (
      values.length > 1 ||
      (localization &&
        (!localization.id || localization.attributes?.locale !== locale))
    ) {
      throw new Error(`Could not verify the ${locale} beta build localization`);
    }
    return localization;
  };
  const localization = await getLocalization();
  // create only when the exact localization is missing
  if (!localization) {
    await request({
      method: "POST",
      path: `/v1/${type}`,
      body: {
        data: {
          type,
          attributes: { locale, whatsNew },
          relationships: { build: { data: { type: "builds", id: buildId } } }
        }
      }
    });
    // keep matching text on retries
  } else if (localization.attributes.whatsNew !== whatsNew) {
    await request({
      method: "PATCH",
      path: `/v1/${type}/${encodeURIComponent(localization.id)}`,
      body: { data: { type, id: localization.id, attributes: { whatsNew } } }
    });
  }

  const verified = await getLocalization();
  // confirm apple stored the exact text
  if (verified?.attributes?.whatsNew !== whatsNew) {
    throw new Error(
      `App Store Connect did not confirm the ${locale} What to Test text`
    );
  }
  return verified.id;
};

// inspect or update one build for its existing internal audience
export const syncTestFlightMetadata = async ({
  appId,
  apply = false,
  versionName,
  buildNumber,
  whatsNew,
  token,
  locale = "en-US",
  waitImplementation = wait,
  fetchImplementation = globalThis.fetch,
  pollAttempts = 24,
  pollIntervalMs = 30_000
}) => {
  const versionPattern = /^\d+(?:\.\d+){0,2}$/u;
  // validate the requested build and metadata before apple writes
  if (
    typeof appId !== "string" ||
    !appId ||
    typeof versionName !== "string" ||
    !versionPattern.test(versionName) ||
    typeof buildNumber !== "string" ||
    !versionPattern.test(buildNumber) ||
    typeof whatsNew !== "string" ||
    !whatsNew.trim() ||
    !locale ||
    !token ||
    !Number.isInteger(pollAttempts) ||
    pollAttempts < 1
  ) {
    throw new Error(
      "An exact iOS version, build number, locale, token and What to Test text are required"
    );
  }

  // use the shared authenticated request helper
  const request = (options) =>
    requestAppStoreConnect({ ...options, fetchImplementation, token });
  const buildQuery = new URLSearchParams({
    "filter[app]": appId,
    "filter[version]": buildNumber,
    "filter[preReleaseVersion.version]": versionName,
    "filter[preReleaseVersion.platform]": "IOS",
    "fields[buildBetaDetails]": "internalBuildState",
    "limit[betaGroups]": "50",
    include: "preReleaseVersion,buildBetaDetail,betaGroups",
    limit: "2"
  });
  // retain the same exact build lookup across reads
  const getBuild = () =>
    readBuild(request, `/v1/builds?${buildQuery}`, buildNumber, versionName);
  let build;
  const attempts = apply ? pollAttempts : 1;
  // wait for processing only during an applied update
  for (let attempt = 0; attempt < attempts; attempt += 1) {
    build = await getBuild();
    // wait until both build and beta details are available
    if (
      build?.processingState === "VALID" &&
      (DISTRIBUTION_STATES.has(build.internalBuildState) ||
        COMPLIANCE_STATES.has(build.internalBuildState))
    )
      break;
    // omit the delay after the last check
    if (attempt + 1 < attempts) await waitImplementation(pollIntervalMs);
  }
  const result = {
    buildId: build?.id ?? null,
    buildNumber,
    versionName,
    locale,
    localizationId: null,
    processingState: build?.processingState ?? null,
    internalBuildState: build?.internalBuildState ?? null,
    internalGroupCount: 0,
    distributed: false,
    blocker: null
  };
  // expose processing and availability failures without mutating another build
  if (
    build?.processingState !== "VALID" ||
    (!DISTRIBUTION_STATES.has(build.internalBuildState) &&
      !COMPLIANCE_STATES.has(build.internalBuildState))
  ) {
    const blocker =
      build?.internalBuildState ?? build?.processingState ?? "BUILD_NOT_FOUND";
    // give preflight a snapshot without waiting or writing
    if (!apply) return { ...result, blocker };
    throw new Error(
      `App Store Connect has not made iOS ${versionName} (${buildNumber}) available: ${blocker}`
    );
  }
  // save and verify the notes only during apply
  if (apply) {
    result.localizationId = await updateWhatToTest(
      request,
      build.id,
      locale,
      whatsNew.trim()
    );
  }

  // leave export compliance answers to the app owner
  if (COMPLIANCE_STATES.has(build.internalBuildState)) {
    return { ...result, blocker: build.internalBuildState };
  }

  const groupQuery = new URLSearchParams({
    "fields[betaGroups]": "isInternalGroup,hasAccessToAllBuilds",
    limit: "200"
  });
  const groups = readCollection(
    await request({
      path: `/v1/apps/${encodeURIComponent(appId)}/betaGroups?${groupQuery}`
    }),
    "beta group"
  ).filter((group) => group.id && group.attributes?.isInternalGroup === true);
  // recognize automatic groups and explicit membership
  const hasAccess = (group, currentBuild) =>
    group.attributes.hasAccessToAllBuilds === true ||
    currentBuild.groupIds.has(group.id);
  const targetGroups = groups.filter(
    (group) => groups.length === 1 || hasAccess(group, build)
  );
  // require a known audience when multiple manual groups exist
  if (!targetGroups.length) {
    return {
      ...result,
      blocker: groups.length
        ? "INTERNAL_GROUP_SELECTION_REQUIRED"
        : "NO_INTERNAL_BETA_GROUPS"
    };
  }
  const missing = targetGroups.filter((group) => !hasAccess(group, build));
  // report existing access and what an apply would assign
  if (!apply) {
    return {
      ...result,
      internalGroupCount: targetGroups.length - missing.length,
      targetInternalGroupCount: targetGroups.length,
      distributed:
        build.internalBuildState === "IN_BETA_TESTING" && missing.length === 0
    };
  }
  // assign only internal groups that need this build
  if (missing.length) {
    await request({
      method: "POST",
      path: `/v1/builds/${encodeURIComponent(build.id)}/relationships/betaGroups`,
      body: { data: missing.map(({ id }) => ({ type: "betaGroups", id })) }
    });
  }

  let internalGroupCount = 0;
  const distributionAttempts = Math.min(pollAttempts, 6);
  // wait briefly for distribution and group membership to be visible
  for (let attempt = 0; attempt < distributionAttempts; attempt += 1) {
    const verified = await getBuild();
    // confirm continuity of the exact uploaded build
    if (!verified || verified.id !== build.id) break;
    result.internalBuildState = verified.internalBuildState;
    internalGroupCount = targetGroups.filter((group) =>
      hasAccess(group, verified)
    ).length;
    // require actual internal availability and the requested audience
    if (
      verified.processingState === "VALID" &&
      verified.internalBuildState === "IN_BETA_TESTING" &&
      internalGroupCount === targetGroups.length
    ) {
      return { ...result, distributed: true, internalGroupCount };
    }
    // surface apple compliance without retrying any writes
    if (COMPLIANCE_STATES.has(verified.internalBuildState)) {
      return {
        ...result,
        internalGroupCount,
        blocker: verified.internalBuildState
      };
    }
    // give group assignment time to propagate
    if (attempt + 1 < distributionAttempts)
      await waitImplementation(Math.min(pollIntervalMs, 5_000));
  }
  return {
    ...result,
    internalGroupCount,
    blocker: "INTERNAL_DISTRIBUTION_NOT_CONFIRMED"
  };
};
