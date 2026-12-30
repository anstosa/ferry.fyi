// @vitest-environment node

import { describe, expect, it, vi } from "vitest";

import { syncTestFlightMetadata } from "../../scripts/update-testflight-metadata.mjs";

const settings = {
  appId: "ferry",
  apply: true,
  versionName: "3.8",
  buildNumber: "263640349",
  whatsNew: "Open Tickets from each route tab.",
  token: "test-token",
  pollAttempts: 3
};

// represent an apple build with related version and beta detail
const build = ({
  betaState = "READY_FOR_BETA_TESTING",
  groupIds = [] as string[],
  platform = "IOS",
  processingState = "VALID",
  versionName = settings.versionName,
  expired = false
} = {}) => ({
  data: [
    {
      type: "builds",
      id: "build-1",
      attributes: { version: settings.buildNumber, processingState, expired },
      relationships: {
        preReleaseVersion: {
          data: { id: "version-1", type: "preReleaseVersions" }
        },
        buildBetaDetail: { data: { id: "detail-1", type: "buildBetaDetails" } },
        betaGroups: { data: groupIds.map((id) => ({ id, type: "betaGroups" })) }
      }
    }
  ],
  included: [
    {
      id: "version-1",
      type: "preReleaseVersions",
      attributes: { version: versionName, platform }
    },
    {
      id: "detail-1",
      type: "buildBetaDetails",
      attributes: { internalBuildState: betaState }
    }
  ]
});

// build a localized what to test response
const notes = (whatsNew = settings.whatsNew) => ({
  data: [
    {
      type: "betaBuildLocalizations",
      id: "localization-1",
      attributes: { locale: "en-US", whatsNew }
    }
  ]
});

// build an existing configured group
const group = (
  id: string,
  isInternalGroup: boolean,
  hasAccessToAllBuilds = false
) => ({
  type: "betaGroups",
  id,
  attributes: { isInternalGroup, hasAccessToAllBuilds }
});

// stage apple responses and expose the actual requests
const mockApple = (...payloads: unknown[]) => {
  const fetchImplementation = vi.fn<
    (url: string, options: RequestInit) => Response
  >(() => {
    // guard against unexpected requests
    if (!payloads.length) {
      throw new Error("Unexpected App Store Connect request");
    }
    const next = payloads.shift();
    return next === null
      ? new Response(null, { status: 204 })
      : Response.json(next);
  });
  const waitImplementation = vi.fn(() => Promise.resolve());
  // capture only state-changing requests
  const writes = () =>
    fetchImplementation.mock.calls.flatMap(([url, options]) =>
      options.method === "GET"
        ? []
        : [
            {
              path: new URL(url).pathname,
              method: options.method,
              body: JSON.parse(String(options.body))
            }
          ]
    );
  return { fetchImplementation, waitImplementation, writes };
};

describe("TestFlight build metadata", () => {
  // wait, create verified notes, and add only the existing internal group
  it("distributes the exact processed iOS build to its internal group", async () => {
    const api = mockApple(
      { data: [] },
      build({ processingState: "PROCESSING", betaState: "PROCESSING" }),
      build(),
      { data: [] },
      notes(),
      notes(),
      { data: [group("external", false), group("internal", true)] },
      null,
      build({ groupIds: ["internal"] }),
      build({ betaState: "IN_BETA_TESTING", groupIds: ["internal"] })
    );

    const result = await syncTestFlightMetadata({ ...settings, ...api });

    const buildQuery = new URL(api.fetchImplementation.mock.calls[0][0])
      .searchParams;
    expect(buildQuery.get("filter[app]")).toBe(settings.appId);
    expect(buildQuery.get("filter[version]")).toBe(settings.buildNumber);
    expect(buildQuery.get("filter[preReleaseVersion.version]")).toBe("3.8");
    expect(buildQuery.get("filter[preReleaseVersion.platform]")).toBe("IOS");
    expect(api.waitImplementation).toHaveBeenCalledTimes(3);
    expect(api.writes()).toEqual([
      {
        path: "/v1/betaBuildLocalizations",
        method: "POST",
        body: {
          data: {
            type: "betaBuildLocalizations",
            attributes: { locale: "en-US", whatsNew: settings.whatsNew },
            relationships: {
              build: { data: { type: "builds", id: "build-1" } }
            }
          }
        }
      },
      {
        path: "/v1/builds/build-1/relationships/betaGroups",
        method: "POST",
        body: { data: [{ type: "betaGroups", id: "internal" }] }
      }
    ]);
    expect(result).toMatchObject({
      buildId: "build-1",
      localizationId: "localization-1",
      distributed: true,
      internalBuildState: "IN_BETA_TESTING",
      internalGroupCount: 1,
      blocker: null
    });
  });

  // preserve an established testing audience on repeat updates
  it("patches the existing localization and uses automatic group access", async () => {
    const available = build({ betaState: "IN_BETA_TESTING" });
    const api = mockApple(
      available,
      notes("Previous test instructions"),
      notes(),
      notes(),
      { data: [group("automatic", true, true), group("other-internal", true)] },
      available
    );

    const result = await syncTestFlightMetadata({ ...settings, ...api });

    expect(api.writes()).toEqual([
      {
        path: "/v1/betaBuildLocalizations/localization-1",
        method: "PATCH",
        body: {
          data: {
            type: "betaBuildLocalizations",
            id: "localization-1",
            attributes: { whatsNew: settings.whatsNew }
          }
        }
      }
    ]);
    expect(result).toMatchObject({ distributed: true, internalGroupCount: 1 });
  });

  // verify localization errors block group changes
  it("reports when apple does not confirm the saved text", async () => {
    const api = mockApple(
      build(),
      notes("Old text"),
      notes(),
      notes("Old text")
    );

    await expect(
      syncTestFlightMetadata({ ...settings, ...api })
    ).rejects.toThrow("did not confirm");
    expect(api.writes()).toHaveLength(1);
    expect(api.writes()[0].path).toContain("betaBuildLocalizations");
  });

  // avoid writing to a different release or platform
  it.each([build({ versionName: "3.7" }), build({ platform: "MAC_OS" })])(
    "rejects incorrect release identity before any writes",
    async (otherBuild) => {
      const api = mockApple(otherBuild);

      await expect(
        syncTestFlightMetadata({ ...settings, ...api })
      ).rejects.toThrow("exact iOS build");
      expect(api.writes()).toEqual([]);
    }
  );

  // stop on a failed or expired target build
  it.each([
    build({ processingState: "FAILED" }),
    build({ expired: true, betaState: "EXPIRED" })
  ])("stops on terminal build errors", async (invalidBuild) => {
    const api = mockApple(invalidBuild);

    await expect(
      syncTestFlightMetadata({ ...settings, ...api })
    ).rejects.toThrow("expired or failed processing");
    expect(api.writes()).toEqual([]);
  });

  // bound processing waits without guessing another build
  it("reports a build still processing after the final check", async () => {
    const pending = build({
      processingState: "PROCESSING",
      betaState: "PROCESSING"
    });
    const api = mockApple(pending, pending, pending);

    await expect(
      syncTestFlightMetadata({ ...settings, ...api })
    ).rejects.toThrow("PROCESSING");
    expect(api.waitImplementation).toHaveBeenCalledTimes(2);
    expect(api.writes()).toEqual([]);
  });

  // report a narrower result when distribution needs export compliance
  it("verifies saved notes and reports the compliance blocker", async () => {
    const api = mockApple(
      build({ betaState: "MISSING_EXPORT_COMPLIANCE" }),
      notes(),
      notes()
    );

    const result = await syncTestFlightMetadata({ ...settings, ...api });

    expect(result).toMatchObject({
      localizationId: "localization-1",
      blocker: "MISSING_EXPORT_COMPLIANCE",
      distributed: false
    });
    expect(api.writes()).toEqual([]);
  });

  // exclude external groups and avoid widening access when identity is unclear
  it.each([
    { groups: [group("external", false)], blocker: "NO_INTERNAL_BETA_GROUPS" },
    {
      groups: [group("first", true), group("second", true)],
      blocker: "INTERNAL_GROUP_SELECTION_REQUIRED"
    }
  ])(
    "reports missing or ambiguous internal audience",
    async ({ groups, blocker }) => {
      const api = mockApple(build(), notes(), notes(), { data: groups });

      const result = await syncTestFlightMetadata({ ...settings, ...api });

      expect(result).toMatchObject({ distributed: false, blocker });
      expect(api.writes()).toEqual([]);
    }
  );

  // inspect the exact build and existing internal audience without writes
  it("reports a ready sole internal group before it receives the build", async () => {
    const api = mockApple(build(), {
      data: [group("external", false), group("internal", true)]
    });
    const result = await syncTestFlightMetadata({
      ...settings,
      ...api,
      apply: false
    });
    expect(result).toMatchObject({
      buildId: "build-1",
      processingState: "VALID",
      internalGroupCount: 0,
      targetInternalGroupCount: 1,
      distributed: false,
      blocker: null
    });
    expect(api.writes()).toEqual([]);
    expect(api.waitImplementation).not.toHaveBeenCalled();
  });

  // surface exact-build and audience blockers before any writes
  it.each([
    { payloads: [{ data: [] }], blocker: "BUILD_NOT_FOUND" },
    {
      payloads: [build({ betaState: "MISSING_EXPORT_COMPLIANCE" })],
      blocker: "MISSING_EXPORT_COMPLIANCE"
    },
    {
      payloads: [
        build(),
        { data: [group("first", true), group("second", true)] }
      ],
      blocker: "INTERNAL_GROUP_SELECTION_REQUIRED"
    }
  ])(
    "reports $blocker in preflight without writing",
    async ({ payloads, blocker }) => {
      const api = mockApple(...payloads);
      await expect(
        syncTestFlightMetadata({ ...settings, ...api, apply: false })
      ).resolves.toMatchObject({ blocker, distributed: false });
      expect(api.writes()).toEqual([]);
      expect(api.waitImplementation).not.toHaveBeenCalled();
    }
  );

  // reject a different release even when no mutation is requested
  it("rejects a mismatched preflight build", async () => {
    const api = mockApple(build({ versionName: "3.7" }));
    await expect(
      syncTestFlightMetadata({ ...settings, ...api, apply: false })
    ).rejects.toThrow("exact iOS build");
    expect(api.writes()).toEqual([]);
  });
});
