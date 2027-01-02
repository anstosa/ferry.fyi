import type { MapPoint } from "shared/contracts/cameras";

const DEGREES_TO_RADIANS = Math.PI / 180;
// ignore dock direction changes within about a tenth of a meter
const DOCK_ALIGNMENT_TOLERANCE = 0.000001;

// match points with usable latitude and longitude
const hasFiniteCoordinates = (point?: MapPoint | null): point is MapPoint =>
  point !== undefined &&
  point !== null &&
  Number.isFinite(point.latitude) &&
  Number.isFinite(point.longitude);

// wrap compass headings and default missing headings to north
export const normalizeVesselHeading = (heading?: number): number => {
  // guard against nonfinite source data
  if (heading === undefined || !Number.isFinite(heading)) {
    return 0;
  }
  return ((heading % 360) + 360) % 360;
};

// point the nearer end of the hull at the dock while keeping its reported axis
export const getDockedVesselHeading = (
  heading: number | undefined,
  vesselLocation: MapPoint,
  dockLocation: MapPoint
): number => {
  const compassHeading = normalizeVesselHeading(heading);
  const radians = compassHeading * DEGREES_TO_RADIANS;
  const east =
    (dockLocation.longitude - vesselLocation.longitude) *
    Math.cos(vesselLocation.latitude * DEGREES_TO_RADIANS);
  const north = dockLocation.latitude - vesselLocation.latitude;
  const towardDock = east * Math.sin(radians) + north * Math.cos(radians);
  return towardDock < -DOCK_ALIGNMENT_TOLERANCE
    ? normalizeVesselHeading(compassHeading + 180)
    : compassHeading;
};

// identify the dock even when the feed still names the completed crossing
export const getNearestDockLocation = (
  vesselLocation: MapPoint,
  departureLocation?: MapPoint | null,
  arrivalLocation?: MapPoint | null
): MapPoint | undefined => {
  // use the known arrival when departure is unavailable
  if (!hasFiniteCoordinates(departureLocation)) {
    return hasFiniteCoordinates(arrivalLocation) ? arrivalLocation : undefined;
  }
  // use the known departure when arrival is unavailable
  if (!hasFiniteCoordinates(arrivalLocation)) {
    return departureLocation;
  }
  // comparing the two docks requires a usable vessel position
  if (!hasFiniteCoordinates(vesselLocation)) {
    return undefined;
  }
  // compare local distances in the same latitude and longitude units
  const distanceSquared = (dockLocation: MapPoint): number => {
    const meanLatitude = (dockLocation.latitude + vesselLocation.latitude) / 2;
    const east =
      (dockLocation.longitude - vesselLocation.longitude) *
      Math.cos(meanLatitude * DEGREES_TO_RADIANS);
    const north = dockLocation.latitude - vesselLocation.latitude;
    return east ** 2 + north ** 2;
  };
  return distanceSquared(arrivalLocation) < distanceSquared(departureLocation)
    ? arrivalLocation
    : departureLocation;
};

// measure progress along the line from departure to arrival
export const getCrossingProgress = (
  vesselLocation: MapPoint,
  departureLocation?: MapPoint | null,
  arrivalLocation?: MapPoint | null
): number | null => {
  // skip incomplete or invalid vessel and dock coordinates
  if (
    !hasFiniteCoordinates(vesselLocation) ||
    !hasFiniteCoordinates(departureLocation) ||
    !hasFiniteCoordinates(arrivalLocation)
  ) {
    return null;
  }
  const meanLatitude =
    (departureLocation.latitude + arrivalLocation.latitude) / 2;
  const longitudeScale = Math.cos(meanLatitude * DEGREES_TO_RADIANS);
  const crossingEast =
    (arrivalLocation.longitude - departureLocation.longitude) * longitudeScale;
  const crossingNorth = arrivalLocation.latitude - departureLocation.latitude;
  const crossingLengthSquared = crossingEast ** 2 + crossingNorth ** 2;
  // coincident docks have no crossing direction
  if (crossingLengthSquared === 0) {
    return null;
  }
  const vesselEast =
    (vesselLocation.longitude - departureLocation.longitude) * longitudeScale;
  const vesselNorth = vesselLocation.latitude - departureLocation.latitude;
  const progress =
    (vesselEast * crossingEast + vesselNorth * crossingNorth) /
    crossingLengthSquared;
  return Math.max(0, Math.min(1, progress));
};

// move the hull center along its heading on screen
const offsetAlongHeading = (
  heading: number | undefined,
  distance: number
): [number, number] => {
  const radians = normalizeVesselHeading(heading) * DEGREES_TO_RADIANS;
  return [Math.sin(radians) * distance, -Math.cos(radians) * distance];
};

// map a north-up offset to the current screen bearing
export const rotateVesselOffset = (
  [x, y]: [number, number],
  bearing: number
): [number, number] => {
  const radians = normalizeVesselHeading(bearing) * DEGREES_TO_RADIANS;
  const cosine = Math.cos(radians);
  const sine = Math.sin(radians);
  return [cosine * x + sine * y, -sine * x + cosine * y];
};

// transfer the fix from stern to bow and ease near either dock
export const getCrossingVesselOffset = (
  heading: number | undefined,
  progress: number | null,
  halfLength: number
): [number, number] => {
  // center the hull when crossing progress is unavailable
  if (progress === null || !Number.isFinite(progress)) {
    return [0, 0];
  }
  const fraction = Math.max(0, Math.min(1, progress));
  const easedFraction = fraction * fraction * (3 - 2 * fraction);
  return offsetAlongHeading(heading, (1 - 2 * easedFraction) * halfLength);
};

// move the center back so the leading end meets the dock coordinate
export const getDockedVesselOffset = (
  heading: number | undefined,
  halfLength: number
): [number, number] => {
  return offsetAlongHeading(heading, -halfLength);
};
