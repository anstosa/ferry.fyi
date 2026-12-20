import { describe, expect, it } from "vitest";

import {
  aggregateOpenaiCameraLanes,
  buildOpenaiCameraDefinitions,
  getOpenaiCameraDefinitions,
  getOpenaiCameraQueueEvidence,
  getOpenaiCameraSlot,
  getOpenaiPredepartureSlot,
} from "../../server/lib/openaiCameraPlanning";
import { OPENAI_CAMERA_SCHEDULE_MINUTES } from "../../server/lib/openaiCameraSchedule";
import type {
  OpenaiCameraImageResult,
  OpenaiCameraOccupancy,
} from "../../server/lib/openaiCameraTypes";
import type { CameraDetectionAreasConfig } from "../../shared/contracts/cameraDetection";
import detectionData from "../../shared/data/camera-detection-areas.json";

// build visible annotated sections
const image = (
  states: (OpenaiCameraOccupancy | null)[],
  passing = false
): OpenaiCameraImageResult => ({
  cameraId: "9166",
  visibilityProblems: false,
  // preserve supplied section identity
  lanes: states.map((occupancyState, index) => ({
    cameraId: "9166",
    laneId: String(index),
    skippedDueToVisibility: occupancyState === null,
    occupancyState,
    passing: occupancyState === null ? null : passing,
  })),
});

// lock slot and lane-combination product rules
describe("OpenAI camera planning", () => {
  // keep scheduler ticks aligned with the approved eligibility slots
  it("schedules every five-minute clock boundary", () => {
    expect(OPENAI_CAMERA_SCHEDULE_MINUTES).toEqual([
      0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55,
    ]);
  });

  // protect the final user correction
  it("resets eligibility on clock slots rather than elapsed cooldown", () => {
    const at = Date.UTC(2026, 9, 23, 10);
    expect(getOpenaiCameraSlot(at + 60_000)).toBe(at);
    expect(getOpenaiCameraSlot(at + 4 * 60_000)).toBe(at);
    expect(getOpenaiCameraSlot(at + 5 * 60_000)).toBe(at + 5 * 60_000);
  });

  // require the tick strictly before predicted departure
  it("uses the previous tick for both exact and off-boundary departures", () => {
    const at = Date.UTC(2026, 9, 23, 10);
    expect(getOpenaiPredepartureSlot(at + 3 * 60_000)).toBe(at);
    expect(getOpenaiPredepartureSlot(at + 10 * 60_000)).toBe(at + 5 * 60_000);
    expect(getOpenaiPredepartureSlot(at + 18 * 60_000)).toBe(at + 15 * 60_000);
  });

  // retain reviewed camera enablement and explicit split-lane identity
  it("groups Clinton lane sections including the irregular lane-six ID", () => {
    const config = structuredClone(
      detectionData
    ) as unknown as CameraDetectionAreasConfig;
    const eligibleIds = config.cameraIds.filter((id) => {
      const camera = config.cameras[id];
      return (
        camera.reviewed === true &&
        camera.detectionEnabled !== false &&
        camera.allowedAreas.length > 0
      );
    });
    expect(
      getOpenaiCameraDefinitions()
        .map(({ cameraId }) => cameraId)
        .sort()
    ).toEqual(eligibleIds.sort());
    expect(
      getOpenaiCameraDefinitions().find(({ cameraId }) => cameraId === "9944")
    ).toBeUndefined();
    // test physical grouping independently of the operator's current eligibility flags
    config.cameraIds = ["9166", "9394", "9728"];
    for (const cameraId of config.cameraIds) {
      config.cameras[cameraId].reviewed = true;
      config.cameras[cameraId].detectionEnabled = true;
    }
    const definitions = buildOpenaiCameraDefinitions(config);
    const holding = definitions.find(({ cameraId }) => cameraId === "9166")!;
    // pin the known pairs independently of editable single sections
    const grouped = holding.physicalLanes.filter(
      ({ sectionIds }) => sectionIds.length > 1
    );
    expect(grouped).toHaveLength(7);
    expect(
      holding.physicalLanes.find(({ laneId }) => laneId.endsWith("_6"))
    ).toEqual({
      laneId: "clinton_holding_lane_6",
      sectionIds: [
        "clinton_clinton_terminal_holding_lane_6_front",
        "clinton_clinton_terminal_queue_lane_6",
      ],
    });
    const groupedSections = new Set(
      grouped.flatMap(({ sectionIds }) => sectionIds)
    );
    // preserve every separately annotated section that has no explicit pairing
    expect(
      holding.physicalLanes.filter(({ sectionIds }) => sectionIds.length === 1)
    ).toEqual(
      detectionData.cameras["9166"].allowedAreas
        .filter(({ id }) => !groupedSections.has(id))
        .map(({ id }) => ({ laneId: id, sectionIds: [id] }))
    );
    const paired = definitions.filter(({ cameraId }) =>
      ["9394", "9728"].includes(cameraId)
    );
    expect(paired[0].markerId).toBe(paired[1].markerId);
  });

  // build request-fresh definitions without changing the scheduled wrapper
  it("builds definitions from an explicit config and metadata snapshot", () => {
    const config = structuredClone(
      detectionData
    ) as unknown as CameraDetectionAreasConfig;
    const cameraId = config.cameraIds.find(
      (id) =>
        config.cameras[id].reviewed &&
        config.cameras[id].detectionEnabled !== false &&
        config.cameras[id].allowedAreas.length > 0
    )!;
    config.cameraIds = [cameraId];
    const definitions = buildOpenaiCameraDefinitions(config, {
      [cameraId]: { orderFromTerminal: 123 },
    });

    expect(definitions).toHaveLength(1);
    expect(definitions[0]).toMatchObject({ cameraId, order: 123 });
  });

  // keep disabled reviewed cameras out of the production scan inventory
  it("omits a reviewed camera when detection is explicitly disabled", () => {
    const config = structuredClone(
      detectionData
    ) as unknown as CameraDetectionAreasConfig;
    const { cameraId } = getOpenaiCameraDefinitions()[0];
    config.cameraIds = [cameraId];
    config.cameras[cameraId].detectionEnabled = false;
    expect(config.cameras[cameraId].reviewed).toBe(true);
    expect(config.cameras[cameraId].allowedAreas.length).toBeGreaterThan(0);
    expect(buildOpenaiCameraDefinitions(config)).toEqual([]);
    config.cameras[cameraId].detectionEnabled = true;
    expect(buildOpenaiCameraDefinitions(config)).toHaveLength(1);
  });

  // require explicit review rather than truthy or missing flags
  it.each([false, undefined, null, 1, "true"])(
    "skips camera definitions with reviewed=%s",
    (reviewed) => {
      const config = structuredClone(
        detectionData
      ) as unknown as CameraDetectionAreasConfig;
      const { cameraId } = getOpenaiCameraDefinitions()[0];
      config.cameraIds = [cameraId];
      Object.assign(config.cameras[cameraId], { reviewed });

      expect(buildOpenaiCameraDefinitions(config)).toEqual([]);
    }
  );

  const values: OpenaiCameraOccupancy[] = ["empty", "low", "high", "full"];
  const expected = [
    ["empty", "low", "low", "high"],
    ["low", "low", "low", "high"],
    ["low", "low", "high", "high"],
    ["high", "high", "high", "full"],
  ];

  // verify all equal-weight front/back combinations
  for (const [frontIndex, front] of values.entries()) {
    // verify both orientations instead of taking the fullest section
    for (const [backIndex, back] of values.entries()) {
      // exercise the documented lookup table
      it(`combines ${front} front and ${back} back`, () => {
        const definition = {
          ...getOpenaiCameraDefinitions()[0],
          cameraId: "9166",
          physicalLanes: [{ laneId: "combined", sectionIds: ["0", "1"] }],
        };
        expect(
          aggregateOpenaiCameraLanes(definition, image([front, back]))
        ).toEqual([
          {
            cameraId: "9166",
            laneId: "combined",
            sectionIds: ["0", "1"],
            occupancyState: expected[frontIndex][backIndex],
            skippedDueToVisibility: false,
          },
        ]);
      });
    }
  }

  // never treat an unobservable half as empty
  it("keeps combined occupancy unknown if a required section is hidden", () => {
    const definition = {
      ...getOpenaiCameraDefinitions()[0],
      physicalLanes: [{ laneId: "combined", sectionIds: ["0", "1"] }],
    };
    expect(
      aggregateOpenaiCameraLanes(definition, image(["full", null]))[0]
    ).toMatchObject({ occupancyState: null, skippedDueToVisibility: true });
  });

  // preserve positive queue evidence in mixed scenes
  it("distinguishes stopped queues, passing traffic and unknown visibility", () => {
    expect(getOpenaiCameraQueueEvidence(image(["high"], true))).toBe("clear");
    expect(getOpenaiCameraQueueEvidence(image([null]))).toBe("unknown");
    expect(getOpenaiCameraQueueEvidence(image(["empty"]))).toBe("clear");
    expect(getOpenaiCameraQueueEvidence(image(["low", null]))).toBe("queued");
    const mixed = image(["high", "low"]);
    mixed.lanes[0].passing = true;
    expect(getOpenaiCameraQueueEvidence(mixed)).toBe("queued");
  });
});
