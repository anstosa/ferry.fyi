import type { MapPoint } from "shared/contracts/cameras";

import { normalizeVesselHeading } from "./vesselMapGeometry";

export interface VesselMarkerPlacement {
  heading: number;
  location: MapPoint;
  offset: [number, number];
}

export interface VesselPlacementTransition {
  from: VesselMarkerPlacement;
  to: VesselMarkerPlacement;
  startedAt: number;
}

// compare coordinates and offsets independently of the hull heading
const samePosition = (
  first: VesselMarkerPlacement,
  second: VesselMarkerPlacement
): boolean =>
  first.location.latitude === second.location.latitude &&
  first.location.longitude === second.location.longitude &&
  first.offset[0] === second.offset[0] &&
  first.offset[1] === second.offset[1];

// interpolate a coordinate or offset component
const mix = (from: number, to: number, fraction: number): number =>
  from + (to - from) * fraction;

// opposite headings share the same axis on a double-ended hull
const shortestHullTurn = (from: number, to: number): number =>
  ((((to - from + 90) % 180) + 180) % 180) - 90;

// ease the coordinates, anchor offset, and hull axis together
export const sampleVesselPlacement = (
  { from, to, startedAt }: VesselPlacementTransition,
  now: number,
  duration: number
): { placement: VesselMarkerPlacement; isAnimating: boolean } => {
  const elapsed = now - startedAt;
  const turn = shortestHullTurn(from.heading, to.heading);
  // settle if the hull has reached its position and axis
  if (
    duration <= 0 ||
    elapsed >= duration ||
    (turn === 0 && samePosition(from, to))
  ) {
    return { placement: to, isAnimating: false };
  }

  const progress = Math.max(0, elapsed / duration);
  const eased = progress * progress * (3 - 2 * progress);
  return {
    isAnimating: true,
    placement: {
      heading: normalizeVesselHeading(from.heading + turn * eased),
      location: {
        latitude: mix(from.location.latitude, to.location.latitude, eased),
        longitude: mix(from.location.longitude, to.location.longitude, eased),
      },
      offset: [
        mix(from.offset[0], to.offset[0], eased),
        mix(from.offset[1], to.offset[1], eased),
      ],
    },
  };
};

// continue from the position already visible when a new target arrives
export const retargetVesselPlacement = (
  current: VesselPlacementTransition | undefined,
  target: VesselMarkerPlacement,
  now: number,
  duration: number
): VesselPlacementTransition => {
  // place new markers directly and settle immediately with reduced motion
  if (!current || duration <= 0) {
    return { from: target, to: target, startedAt: now };
  }
  // keep the current timing when a refresh returns the same target
  if (
    samePosition(current.to, target) &&
    current.to.heading === target.heading
  ) {
    return current;
  }
  return {
    from: sampleVesselPlacement(current, now, duration).placement,
    to: target,
    startedAt: now,
  };
};
