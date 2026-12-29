import { getErrorMessage, getLogError } from "~/lib/errors";
import logger from "~/lib/logger";
import type { Schedule } from "~/models/Schedule";
import type { NotificationRefreshCapture } from "~/services/notifications/runner";

import { updateEstimatesIsolated } from "../forecastIsolation";
import { updateTideForecasts } from "../tides/updateForecasts";
import { updateWeatherForecasts } from "../weather/updateForecasts";
import { setWsfCoreReady, setWsfWarming } from "./api";
import { hydrateWsfSeed } from "./seed";
import { updateCameras } from "./updateCameras";
import { updateCapacity } from "./updateCapacity";
import { updateNormalRouteVessels } from "./updateNormalRouteVessels";
import { updateRoutes } from "./updateRoutes";
import { updateSchedules } from "./updateSchedules";
import { updateTerminals } from "./updateTerminals";
import { updateVessels, updateVesselStatus } from "./updateVessels";

const MAX_LEGACY_EVENTS_PER_REFRESH = 512;
const ESTIMATE_REFRESH_INTERVAL_MS = 5 * 60 * 1000;
const ENVIRONMENT_REFRESH_INTERVAL_MS = 60 * 60 * 1000;

interface ShortRefreshOptions {
  notifications?: NotificationRefreshCapture;
}

interface BackgroundRefreshOptions {
  sendNotifications?: boolean;
}

// capture ordered source observations without resolving any recipients
const captureNotificationSource = async (
  capture: NotificationRefreshCapture
): Promise<void> => {
  const [cancellation, delay, lifecycle] = await Promise.all([
    import("../cancellationNotifications"),
    import("../delayNotifications"),
    import("../sailingLifecycleNotifications"),
  ]);
  const cancellations = capture.batchAllowed
    ? cancellation.captureCancellationNotifications()
    : undefined;
  const delays = capture.batchAllowed
    ? delay.captureDelayNotifications()
    : undefined;
  const phases = lifecycle.captureSailingLifecycleNotifications(
    new Date(),
    capture.batchAllowed
  );
  capture.phases.push(...phases.due);
  capture.trips.push(...phases.trips);
  capture.vessels = lifecycle.capturePublicVesselStatuses();
  // full or oversized legacy work keeps its process markers repeatable
  if (!cancellations || !delays) {
    return;
  }
  if (
    cancellations.events.length + delays.events.length + phases.legacy.length >
    MAX_LEGACY_EVENTS_PER_REFRESH
  ) {
    logger.warn("Legacy notification refresh capacity exceeded");
    return;
  }
  capture.markers.push(cancellations.commit, delays.commit, phases.commit);
  // keep cancellation before delay and boarding/departure
  if (cancellations.events.length) {
    capture.deliveries.push((until, owned) =>
      cancellation.sendCancellationNotifications(
        cancellations.events,
        until,
        owned
      )
    );
  }
  // keep delay before lifecycle candidates
  if (delays.events.length) {
    capture.deliveries.push((until, owned) =>
      delay.sendDelayNotifications(delays.events, until, owned)
    );
  }
  // boarding and departure follow all prior category candidates
  if (phases.legacy.length) {
    capture.deliveries.push((until, owned) =>
      lifecycle.sendSailingLifecycleNotifications(phases.legacy, until, owned)
    );
  }
};

let estimateRefreshPromise: Promise<void> | null = null;
let lastEstimateRefreshStartedAt = 0;
let lastTideForecastRefreshStartedAt = 0;
let lastWeatherForecastRefreshStartedAt = 0;
let longRefreshPromise: Promise<void> | null = null;
let shortRefreshPromise: Promise<void> | null = null;
let tideForecastRefreshPromise: Promise<void> | null = null;
let weatherForecastRefreshPromise: Promise<void> | null = null;

// refresh estimates without blocking short refresh
const refreshEstimatesBestEffort = (schedules: Schedule[]): void => {
  // empty estimate guard
  if (!schedules.length) {
    return;
  }
  // overlap guard
  if (estimateRefreshPromise) {
    logger.info("Skipped estimate refresh; previous refresh is still running");
    return;
  }
  const now = Date.now();
  // rate limit guard
  if (now - lastEstimateRefreshStartedAt < ESTIMATE_REFRESH_INTERVAL_MS) {
    logger.info("Skipped estimate refresh; recent refresh already ran");
    return;
  }
  lastEstimateRefreshStartedAt = now;
  estimateRefreshPromise = updateEstimatesIsolated(schedules)
    .catch((error: unknown) => {
      // estimate failure log
      logger.error(
        `Estimate refresh failed: ${getErrorMessage(error)}`,
        getLogError(error)
      );
    })
    .finally(() => {
      // clear in-flight estimate guard
      estimateRefreshPromise = null;
    });
};

// refresh tide forecasts without blocking short refresh
const refreshTideForecastsBestEffort = (): void => {
  // overlap guard
  if (tideForecastRefreshPromise) {
    logger.info(
      "Skipped tide forecast refresh; previous refresh is still running"
    );
    return;
  }
  const now = Date.now();
  // rate limit guard
  if (
    now - lastTideForecastRefreshStartedAt <
    ENVIRONMENT_REFRESH_INTERVAL_MS
  ) {
    logger.info("Skipped tide forecast refresh; recent refresh already ran");
    return;
  }
  lastTideForecastRefreshStartedAt = now;
  tideForecastRefreshPromise = updateTideForecasts()
    .then(() => undefined)
    .catch((error: unknown) => {
      // tide failure log
      logger.error(
        `Tide forecast refresh failed: ${getErrorMessage(error)}`,
        getLogError(error)
      );
    })
    .finally(() => {
      // clear in-flight tide guard
      tideForecastRefreshPromise = null;
    });
};

// refresh weather forecasts without blocking short refresh
const refreshWeatherForecastsBestEffort = (): void => {
  // overlap guard
  if (weatherForecastRefreshPromise) {
    logger.info(
      "Skipped weather forecast refresh; previous refresh is still running"
    );
    return;
  }
  const now = Date.now();
  // rate limit guard
  if (
    now - lastWeatherForecastRefreshStartedAt <
    ENVIRONMENT_REFRESH_INTERVAL_MS
  ) {
    logger.info("Skipped weather forecast refresh; recent refresh already ran");
    return;
  }
  lastWeatherForecastRefreshStartedAt = now;
  weatherForecastRefreshPromise = updateWeatherForecasts()
    .then(() => undefined)
    .catch((error: unknown) => {
      // weather failure log
      logger.error(
        `Weather forecast refresh failed: ${getErrorMessage(error)}`,
        getLogError(error)
      );
    })
    .finally(() => {
      // clear in-flight weather guard
      weatherForecastRefreshPromise = null;
    });
};

// load instant seed
export const initializeWsfSeed = (): void => {
  hydrateWsfSeed();
  setWsfCoreReady(true);
};

// run long refresh work
const runLongRefresh = async (
  notifications?: NotificationRefreshCapture
): Promise<void> => {
  setWsfWarming(true);
  try {
    await Promise.all([updateCameras(), updateVessels()]);
    // routes relies on vessels
    await updateRoutes();
    // terminals relies on routes and cameras
    await updateTerminals(notifications ? { notifications } : undefined);
    setWsfCoreReady(true);
  } finally {
    // clear warming state
    setWsfWarming(false);
  }
};

// warm long refresh caches under the current operation
export const updateLong = async (
  notifications?: NotificationRefreshCapture
): Promise<void> => {
  // overlap guard
  if (longRefreshPromise) {
    logger.info("Skipped long WSF refresh; previous refresh is still running");
    return;
  }
  longRefreshPromise = runLongRefresh(notifications).finally(() => {
    // clear in-flight guard
    longRefreshPromise = null;
  });
  await longRefreshPromise;
};

// run daily route-vessel inference
export const updateDaily = async (): Promise<void> => {
  await updateNormalRouteVessels();
};

// run schedule cache refresh
export const updateScheduleCache = async (): Promise<void> => {
  await updateSchedules();
};

// run short refresh work
const runShortRefresh = async (
  options: ShortRefreshOptions = {}
): Promise<void> => {
  // short refresh
  try {
    await updateVesselStatus();
    const updatedSchedules = await updateCapacity();
    refreshEstimatesBestEffort(updatedSchedules);
    // capture is given only to the existing notifying operation
    if (options.notifications) {
      await captureNotificationSource(options.notifications);
    }
  } finally {
    // tide best-effort
    refreshTideForecastsBestEffort();
    // weather best-effort
    refreshWeatherForecastsBestEffort();
  }
};

// serialize source refresh without provider or recipient work
const runShortRefreshWithOverlapGuard = async (
  options: ShortRefreshOptions = {}
): Promise<void> => {
  // overlap guard
  if (shortRefreshPromise) {
    logger.info("Skipped short WSF refresh; previous refresh is still running");
    return;
  }
  shortRefreshPromise = runShortRefresh(options).finally(() => {
    // clear in-flight guard
    shortRefreshPromise = null;
  });
  await shortRefreshPromise;
};

// refresh user caches
export const updateUserFacingStatus = async (): Promise<void> => {
  await runShortRefreshWithOverlapGuard();
};

// refresh scheduler jobs
export const updateShort = async (
  notifications?: NotificationRefreshCapture
): Promise<void> => {
  await runShortRefreshWithOverlapGuard({ notifications });
};

// run background refresh
export const refreshWsfInBackground = (
  options: BackgroundRefreshOptions = {}
): void => {
  const shortRefresh =
    options.sendNotifications === false ? updateUserFacingStatus : updateShort;
  // warm user-facing caches
  updateLong()
    .then(() => shortRefresh())
    .then(updateScheduleCache)
    .catch((error: Error) => {
      logger.error(`WSF background refresh failed: ${error.message}`, error);
      setWsfWarming(false);
    });
};
