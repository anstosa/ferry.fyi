import type { Vessel } from "shared/contracts/vessels";
import ROUTES from "shared/data/route-terminal-ids.json";

const routeCountByTerminal = new Map<string, number>();
// use the canonical route catalog to identify exclusive terminals
for (const { terminalIds } of Object.values(ROUTES)) {
  // count the routes that serve each terminal
  for (const terminalId of terminalIds) {
    routeCountByTerminal.set(
      terminalId,
      (routeCountByTerminal.get(terminalId) ?? 0) + 1
    );
  }
}

interface VesselAssignmentSet {
  identity: string;
  vessels: Vessel[];
}

export function getVesselAssignmentSet(vessels: Vessel[]): VesselAssignmentSet {
  const vesselsById = new Map<string, Vessel>();
  for (const vessel of vessels) {
    if (!vesselsById.has(vessel.id)) {
      vesselsById.set(vessel.id, vessel);
    }
  }
  return {
    identity: `assignments:${JSON.stringify([...vesselsById.keys()].sort())}`,
    vessels: [...vesselsById.values()],
  };
}

// distinguish missing endpoint data from a confirmed different route
export function getVesselRouteMatch(
  vessel: Vessel,
  terminalIds: ReadonlySet<string>
): boolean | undefined {
  const { departingTerminalId = 0, arrivingTerminalId = 0 } = vessel;
  // either reported endpoint can rule out this route
  if (
    (departingTerminalId > 0 &&
      !terminalIds.has(String(departingTerminalId))) ||
    (arrivingTerminalId > 0 && !terminalIds.has(String(arrivingTerminalId)))
  ) {
    return false;
  }
  // distinguish a complete crossing from duplicate endpoint data
  if (departingTerminalId > 0 && arrivingTerminalId > 0) {
    return departingTerminalId === arrivingTerminalId ? undefined : true;
  }
  // a single endpoint identifies a route only at an exclusive terminal
  const terminalId =
    departingTerminalId > 0 ? departingTerminalId : arrivingTerminalId;
  return routeCountByTerminal.get(String(terminalId)) === 1 ? true : undefined;
}
