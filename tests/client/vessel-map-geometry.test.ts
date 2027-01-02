import { describe, expect, it } from "vitest";

import {
  getCrossingProgress,
  getCrossingVesselOffset,
  getDockedVesselHeading,
  getNearestDockLocation,
  getDockedVesselOffset,
  normalizeVesselHeading,
  rotateVesselOffset,
} from "../../client/lib/vesselMapGeometry";

describe("vessel map geometry", () => {
  // check screen axes and wraparound for docked placement
  it.each([
    [0, 0, 27],
    [90, -27, 0],
    [180, 0, -27],
    [-90, 27, 0],
    [450, -27, 0],
  ])("keeps the leading end at the dock for heading %s", (heading, x, y) => {
    const [dx, dy] = getDockedVesselOffset(heading, 27);
    expect(dx).toBeCloseTo(x);
    expect(dy).toBeCloseTo(y);
  });

  // diagonal offsets move the hull exactly half its displayed length
  it("places a diagonal hull along its heading at the dock", () => {
    const [x, y] = getDockedVesselOffset(135, 30);
    expect(x).toBeCloseTo(-30 / Math.SQRT2);
    expect(y).toBeCloseTo(-30 / Math.SQRT2);
    expect(Math.hypot(x, y)).toBeCloseTo(30);
  });

  // missing headings still produce a consistent rotation and offset
  it.each([undefined, NaN, Infinity])(
    "defaults heading %s to north",
    (heading) => {
      expect(normalizeVesselHeading(heading)).toBe(0);
      const [x, y] = getDockedVesselOffset(heading, 27);
      expect(x).toBeCloseTo(0);
      expect(y).toBeCloseTo(27);
    }
  );

  // hold the reported axis and choose whichever end is closer to the dock
  it.each([
    [-122.99, 90],
    [-123.01, 270],
    [-123.0000001, 90],
    [-123, 90],
  ])("selects the dock-facing end at longitude %s", (longitude, expected) => {
    const vesselLocation = { latitude: 48, longitude: -123 };
    const dockLocation = { latitude: 48, longitude };
    expect(getDockedVesselHeading(90, vesselLocation, dockLocation)).toBe(
      expected
    );
  });
});

describe("nearest dock", () => {
  const departure = { latitude: 48, longitude: -123 };
  const arrival = { latitude: 48, longitude: -122 };

  // dock at either end of the last reported crossing and prefer departure on a tie
  it.each([
    [-122.9, departure],
    [-122.1, arrival],
    [-122.5, departure],
  ])("selects the nearest known dock at longitude %s", (longitude, dock) => {
    expect(
      getNearestDockLocation({ latitude: 48, longitude }, departure, arrival)
    ).toBe(dock);
  });

  // skip unusable coordinates while retaining a known endpoint
  it("uses the remaining valid dock when either endpoint is unavailable", () => {
    const invalidDock = { latitude: NaN, longitude: -122 };
    expect(getNearestDockLocation(departure, null, arrival)).toBe(arrival);
    expect(getNearestDockLocation(arrival, invalidDock, arrival)).toBe(arrival);
    expect(getNearestDockLocation(departure, departure, invalidDock)).toBe(
      departure
    );
    expect(getNearestDockLocation(departure, invalidDock)).toBeUndefined();
  });

  // a longitude difference at puget sound latitudes covers less ground
  it("weights longitude when comparing the two dock distances", () => {
    const vessel = { latitude: 48, longitude: -123 };
    const north = { latitude: 48.008, longitude: -123 };
    const east = { latitude: 48, longitude: -122.99 };
    expect(getNearestDockLocation(vessel, north, east)).toBe(east);
  });
});

describe("crossing anchor geometry", () => {
  const departure = { latitude: 48, longitude: -123 };
  const arrival = { latitude: 48, longitude: -122 };

  // follow the direction of travel and clamp positions beyond either dock
  it.each([
    [-123.25, 0],
    [-123, 0],
    [-122.75, 0.25],
    [-122.5, 0.5],
    [-122, 1],
    [-121.75, 1],
  ])("projects longitude %s to crossing progress %s", (longitude, progress) => {
    const position = { latitude: 48.01, longitude };
    expect(getCrossingProgress(position, departure, arrival)).toBeCloseTo(
      progress
    );
    expect(getCrossingProgress(position, arrival, departure)).toBeCloseTo(
      1 - progress
    );
  });

  // longitude covers less ground per degree than latitude at this crossing
  it("accounts for latitude when projecting a diagonal crossing", () => {
    const start = { latitude: 59.99, longitude: -123.01 };
    const finish = { latitude: 60.01, longitude: -122.97 };
    const vessel = { latitude: finish.latitude, longitude: start.longitude };
    expect(getCrossingProgress(vessel, start, finish)).toBeCloseTo(0.5);
  });

  // unknown geometry leaves the reported fix centered
  it("skips unknown, invalid, and coincident crossing endpoints", () => {
    expect(getCrossingProgress(departure, null, arrival)).toBeNull();
    expect(getCrossingProgress(departure, departure, departure)).toBeNull();
    expect(
      getCrossingProgress(departure, departure, {
        ...arrival,
        longitude: NaN,
      })
    ).toBeNull();
    expect(getCrossingVesselOffset(90, null, 30)).toEqual([0, 0]);
  });

  // transfer the anchor gradually from the stern through the center to the bow
  it.each([
    [0, 30],
    [0.25, 20.625],
    [0.5, 0],
    [0.75, -20.625],
    [1, -30],
  ])("moves an eastbound hull by %s crossing progress", (progress, offset) => {
    const [x, y] = getCrossingVesselOffset(90, progress, 30);
    expect(x).toBeCloseTo(offset);
    expect(y).toBeCloseTo(0);
  });

  // verify the screen offset reverses with the compass heading
  it("places the stern at departure and bow at arrival on a diagonal", () => {
    const [departureX, departureY] = getCrossingVesselOffset(315, 0, 30);
    const [arrivalX, arrivalY] = getCrossingVesselOffset(315, 1, 30);
    expect(departureX).toBeCloseTo(-30 / Math.SQRT2);
    expect(departureY).toBeCloseTo(-30 / Math.SQRT2);
    expect(arrivalX).toBeCloseTo(-departureX);
    expect(arrivalY).toBeCloseTo(-departureY);
  });

  // an eastward offset points up when the camera faces east
  it.each([90, 450, -270])(
    "rotates east toward screen up at %s°",
    (bearing) => {
      const [x, y] = rotateVesselOffset([30, 0], bearing);
      expect(x).toBeCloseTo(0);
      expect(y).toBeCloseTo(-30);
    }
  );

  // rotating the camera keeps the anchor the same distance from the center
  it("preserves offset length through a diagonal camera turn", () => {
    const [x, y] = rotateVesselOffset([3, 4], 45);
    expect(x).toBeCloseTo(7 / Math.SQRT2);
    expect(y).toBeCloseTo(1 / Math.SQRT2);
    expect(Math.hypot(x, y)).toBeCloseTo(5);
  });
});
