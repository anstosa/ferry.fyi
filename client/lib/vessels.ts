import { useEffect, useState } from "react";
import { Vessel, VesselSnapshot } from "shared/contracts/vessels";
import { sortBy } from "shared/lib/arrays";
import { values } from "shared/lib/objects";

import { get, post } from "~/lib/api";

const API_VESSELS = "/vessels";
const getApiVessel = (id: string): string => `/vessels/${id}`;
const LIVE_VESSEL_SNAPSHOT_MAX_AGE_MS = 55 * 1000;

type FleetSnapshot = { sourceUpdatedAt: number | null; vessels: Vessel[] };

let hasAll = false;
const vesselCache: Record<string, Vessel> = {};
let fleetRequestId = 0;
let pendingFleetRead: Promise<FleetSnapshot> | undefined;
let latestVesselSnapshot:
  | { receivedAt: number; requestId: number; snapshot: FleetSnapshot }
  | undefined;

// get vessel data by id
// loads from cache if possible
export const getVessel = async (id: string): Promise<Vessel> => {
  let vessel = vesselCache?.[id];
  if (!vessel) {
    vessel = await get<Vessel>(getApiVessel(id));
    // eslint-disable-next-line require-atomic-updates
    vesselCache[id] = vessel;
  }
  return vessel;
};

export const getVessels = async (
  options: { force?: boolean } = {}
): Promise<Vessel[]> => {
  // cache refresh guard
  if (options.force || !hasAll) {
    Object.assign(vesselCache, await get(API_VESSELS));
    // eslint-disable-next-line require-atomic-updates
    hasAll = true;
  }
  return sortBy(values(vesselCache), "name");
};

// publish fleet responses in request order
const storeVesselSnapshot = (
  { sourceUpdatedAt, vessels }: VesselSnapshot,
  requestId: number
): FleetSnapshot => {
  // source time is the oldest observation in the roster and can decrease
  if (latestVesselSnapshot && requestId < latestVesselSnapshot.requestId) {
    return latestVesselSnapshot.snapshot;
  }
  Object.keys(vesselCache).forEach((id) => delete vesselCache[id]);
  Object.assign(vesselCache, vessels);
  hasAll = true;
  const snapshot = {
    sourceUpdatedAt,
    vessels: sortBy(values(vesselCache), "name"),
  };
  latestVesselSnapshot = { receivedAt: Date.now(), requestId, snapshot };
  return snapshot;
};

// read a cached fleet or share the current network request
export const getVesselSnapshot = (
  options: { maxAgeMs?: number } = {}
): Promise<FleetSnapshot> => {
  const snapshotAge = latestVesselSnapshot
    ? Date.now() - latestVesselSnapshot.receivedAt
    : null;
  // use the most recently accepted snapshot while its cache entry is young
  if (
    latestVesselSnapshot &&
    snapshotAge !== null &&
    snapshotAge >= 0 &&
    snapshotAge < (options.maxAgeMs ?? 0)
  ) {
    return Promise.resolve(latestVesselSnapshot.snapshot);
  }
  // callers joining an existing get share its original request order
  if (!pendingFleetRead) {
    const requestId = ++fleetRequestId;
    pendingFleetRead = get<VesselSnapshot>("/vessels/snapshot")
      .then((snapshot) => storeVesselSnapshot(snapshot, requestId))
      .finally(() => {
        // release the shared read after either outcome
        pendingFleetRead = undefined;
      });
  }
  return pendingFleetRead;
};

// start a distinct refresh command with its own request order
export const refreshVessels = async (): Promise<FleetSnapshot> => {
  const requestId = ++fleetRequestId;
  return storeVesselSnapshot(
    await post<VesselSnapshot>("/vessels/refresh", {}),
    requestId
  );
};

export const useLiveVessels = (
  isEnabled: boolean,
  refreshMs: number
): Vessel[] => {
  const [vessels, setVessels] = useState<Vessel[]>([]);

  useEffect(() => {
    // enabled guard
    if (!isEnabled) {
      setVessels([]);
      return;
    }
    let isMounted = true;
    let isRefreshing = false;
    const updateVessels = async (): Promise<void> => {
      if (isRefreshing || document.visibilityState !== "visible") {
        return;
      }
      isRefreshing = true;
      try {
        const { vessels } = await getVesselSnapshot({
          maxAgeMs: LIVE_VESSEL_SNAPSHOT_MAX_AGE_MS,
        });
        // mount guard
        if (isMounted) {
          setVessels(vessels);
        }
      } finally {
        // eslint-disable-next-line require-atomic-updates -- this effect owns the flag.
        isRefreshing = false;
      }
    };

    updateVessels().catch(console.error);
    const interval = window.setInterval(() => {
      updateVessels().catch(console.error);
    }, refreshMs);
    const handleVisibilityChange = (): void => {
      updateVessels().catch(console.error);
    };
    document.addEventListener("visibilitychange", handleVisibilityChange);
    return () => {
      isMounted = false;
      window.clearInterval(interval);
      document.removeEventListener("visibilitychange", handleVisibilityChange);
    };
  }, [isEnabled, refreshMs]);

  return vessels;
};
