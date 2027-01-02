import { describe, expect, it } from "vitest";

import {
  retargetVesselPlacement,
  sampleVesselPlacement,
  type VesselMarkerPlacement,
} from "../../client/lib/vesselMarkerMotion";

describe("vessel marker motion", () => {
  const duration = 800;
  const underway: VesselMarkerPlacement = {
    heading: 90,
    location: { latitude: 47, longitude: -122 },
    offset: [20, -10],
  };
  const docked: VesselMarkerPlacement = {
    heading: 270,
    location: { latitude: 47.002, longitude: -122.004 },
    offset: [30, 0],
  };

  // begin with the first observation already in place
  it("places a newly visible ferry directly at its observed position", () => {
    const transition = retargetVesselPlacement(
      undefined,
      underway,
      0,
      duration
    );
    expect(sampleVesselPlacement(transition, 0, duration)).toEqual({
      placement: underway,
      isAnimating: false,
    });
  });

  // move the coordinates and the anchor along the same easing curve
  it("eases a ferry into its docked position through intermediate frames", () => {
    const initial = retargetVesselPlacement(undefined, underway, 0, duration);
    const transition = retargetVesselPlacement(initial, docked, 0, duration);
    const start = sampleVesselPlacement(transition, 0, duration);
    expect(start.placement.location).toEqual(underway.location);
    expect(start.placement.offset).toEqual(underway.offset);
    expect(start.placement.heading).toBe(underway.heading);

    const quarter = sampleVesselPlacement(transition, 200, duration);
    expect(quarter.placement.offset).toEqual([21.5625, -8.4375]);
    const midpoint = sampleVesselPlacement(transition, 400, duration);
    expect(midpoint.placement.location.latitude).toBeCloseTo(47.001);
    expect(midpoint.placement.location.longitude).toBeCloseTo(-122.002);
    expect(midpoint.placement.offset).toEqual([25, -5]);
    expect(midpoint.placement.heading).toBe(underway.heading);
    expect(midpoint.isAnimating).toBe(true);
    expect(sampleVesselPlacement(transition, duration, duration)).toEqual({
      placement: docked,
      isAnimating: false,
    });
  });

  // a turn should animate even when the fix and anchor stay at the same point
  it("eases a heading-only change from one visible axis to the next", () => {
    const initial = retargetVesselPlacement(undefined, underway, 0, duration);
    const target = { ...underway, heading: 115 };
    const turn = retargetVesselPlacement(initial, target, 0, duration);
    expect(sampleVesselPlacement(turn, 0, duration).placement.heading).toBe(90);
    expect(sampleVesselPlacement(turn, 400, duration)).toEqual({
      placement: { ...underway, heading: 102.5 },
      isAnimating: true,
    });
    expect(sampleVesselPlacement(turn, duration, duration)).toEqual({
      placement: target,
      isAnimating: false,
    });
  });

  // cross compass north along the short turn in either direction
  it.each([
    [359, 1],
    [1, 359],
  ])("turns through north from %s to %s", (from, to) => {
    const initial = retargetVesselPlacement(
      undefined,
      { ...underway, heading: from },
      0,
      duration
    );
    const turn = retargetVesselPlacement(
      initial,
      { ...underway, heading: to },
      0,
      duration
    );
    expect(sampleVesselPlacement(turn, 400, duration).placement.heading).toBe(
      0
    );
    expect(
      sampleVesselPlacement(turn, duration, duration).placement.heading
    ).toBe(to);
  });

  // reversing along an unchanged axis does not require an animation frame
  it("settles a stationary 180 degree reversal immediately", () => {
    const initial = retargetVesselPlacement(undefined, underway, 0, duration);
    const target = { ...underway, heading: 270 };
    const reversal = retargetVesselPlacement(initial, target, 0, duration);
    expect(sampleVesselPlacement(reversal, 0, duration)).toEqual({
      placement: target,
      isAnimating: false,
    });
  });

  // begin each correction from the frame the user was already seeing
  it("starts an interrupted departure without jumping from the current frame", () => {
    const initial = retargetVesselPlacement(undefined, underway, 0, duration);
    const arrival = retargetVesselPlacement(
      initial,
      { ...docked, heading: 115 },
      0,
      duration
    );
    const visible = sampleVesselPlacement(arrival, 240, duration).placement;
    const departure = retargetVesselPlacement(arrival, underway, 240, duration);
    const resumed = sampleVesselPlacement(departure, 240, duration).placement;
    expect(visible.heading).toBeCloseTo(95.4);
    expect(resumed).toEqual(visible);
    expect(sampleVesselPlacement(departure, 1040, duration)).toEqual({
      placement: underway,
      isAnimating: false,
    });
  });

  // compare values so polling cannot keep an animation from finishing
  it("keeps the original timing on an equivalent update", () => {
    const initial = retargetVesselPlacement(undefined, underway, 0, duration);
    const arrival = retargetVesselPlacement(initial, docked, 0, duration);
    const refreshed: VesselMarkerPlacement = {
      ...docked,
      location: { ...docked.location },
      offset: [...docked.offset],
    };
    expect(retargetVesselPlacement(arrival, refreshed, 200, duration)).toBe(
      arrival
    );
    expect(retargetVesselPlacement(arrival, refreshed, 900, duration)).toBe(
      arrival
    );
    expect(sampleVesselPlacement(arrival, duration, duration).isAnimating).toBe(
      false
    );
  });

  // reduced motion settles the current position even if the target repeats
  it("settles an active transition immediately with reduced motion", () => {
    const initial = retargetVesselPlacement(undefined, underway, 0, duration);
    const arrival = retargetVesselPlacement(initial, docked, 0, duration);
    const settled = retargetVesselPlacement(arrival, docked, 320, 0);
    expect(sampleVesselPlacement(arrival, 320, 0)).toEqual({
      placement: docked,
      isAnimating: false,
    });
    expect(sampleVesselPlacement(settled, 320, duration)).toEqual({
      placement: docked,
      isAnimating: false,
    });
  });
});
