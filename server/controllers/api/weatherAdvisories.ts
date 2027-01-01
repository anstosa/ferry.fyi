import { type RequestHandler, Router } from "express";
import type { RouteWeatherAdvisories } from "shared/contracts/weatherAdvisories";
import routeTerminalIds from "shared/data/route-terminal-ids.json";

export const weatherAdvisoriesRouter = Router();

// keep the legacy declaration provider-free
const getRouteWeatherAdvisories: RequestHandler = (request, response) => {
  const { departingId, arrivingId } = request.params;
  // reject non-scalar path values before pair lookup
  if (typeof departingId !== "string" || typeof arrivingId !== "string") {
    return response.status(404).send();
  }
  const admitted =
    departingId !== arrivingId &&
    Object.values(routeTerminalIds).some(
      // use the same canonical pair authority as native dispatch
      ({ terminalIds }) =>
        terminalIds.includes(departingId) && terminalIds.includes(arrivingId)
    );
  // reject unknown and unrelated terminal pairs
  if (!admitted) {
    return response.status(404).send();
  }
  // prettier-ignore
  const body: RouteWeatherAdvisories = {
    source: "nws",
    departingId,
    arrivingId,
    status: "unavailable",
    reason: "source-unavailable",
    lastCheckedAt: null
  };
  return response.send(body);
};

weatherAdvisoriesRouter.get(
  "/:departingId/:arrivingId",
  getRouteWeatherAdvisories
);
