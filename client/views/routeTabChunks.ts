import { lazy } from "react";

import type { RouteView } from "~/lib/routeViews";

const loadAlertSubscription = () =>
  import("./AlertSubscription").then(({ AlertSubscription }) => ({
    default: AlertSubscription,
  }));
export const AlertSubscription = lazy(loadAlertSubscription);
const loadBulletins = () =>
  import("./Bulletins").then(({ Bulletins }) => ({ default: Bulletins }));
export const Bulletins = lazy(loadBulletins);
const loadCameras = () =>
  import("./Cameras").then(({ Cameras }) => ({ default: Cameras }));
export const Cameras = lazy(loadCameras);
const loadFares = () =>
  import("./Fares").then(({ Fares }) => ({ default: Fares }));
export const Fares = lazy(loadFares);
const loadMap = () =>
  import("./Map").then(({ Map }) => ({
    default: Map,
  }));
export const Map = lazy(loadMap);
// load the leave-now form only when its route tab opens
const loadNavigation = () =>
  import("./Navigation").then(({ Navigation }) => ({ default: Navigation }));
export const Navigation = lazy(loadNavigation);
const loadSchedule = () =>
  import("./Schedule").then(({ Schedule }) => ({ default: Schedule }));
export const Schedule = lazy(loadSchedule);
const loadTerminalDetails = () =>
  import("./TerminalDetails").then(({ TerminalDetails }) => ({
    default: TerminalDetails,
  }));
export const TerminalDetails = lazy(loadTerminalDetails);

// select the lazy tab for a terminal route
const routeViewForPath = (pathname: string): RouteView => {
  const parts = pathname.split("/").filter(Boolean);
  const view = parts[parts.length - 1];
  return view === "cameras" ||
    view === "terminal" ||
    view === "fare" ||
    view === "map" ||
    view === "navigation" ||
    view === "alerts" ||
    view === "subscribe"
    ? view
    : "schedule";
};

/** Load only the selected route tab before replacing a seeded page. */
export const preloadRouteView = async (pathname: string): Promise<void> => {
  switch (routeViewForPath(pathname)) {
    // preload the leave-now form for direct navigation links
    case "navigation":
      await loadNavigation();
      return;
    case "cameras":
      await loadCameras();
      return;
    case "terminal":
      await loadTerminalDetails();
      return;
    case "fare":
      await loadFares();
      return;
    case "map":
      await loadMap();
      return;
    case "alerts":
      await loadBulletins();
      return;
    case "subscribe":
      await loadAlertSubscription();
      return;
    case "schedule":
      await loadSchedule();
  }
};
