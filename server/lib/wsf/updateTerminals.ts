import { DateTime } from "luxon";
import { getStaticPublicSsrTerminalSlug } from "shared/lib/ssrRouteMatch";

import logger from "~/lib/logger";
import { formatLogBlock, formatTerminalList } from "~/lib/logging";
import { sendPush } from "~/lib/push";
import {
  getSubscribedTerminalPushMessages,
  type SubscribedTerminalPushInput,
} from "~/lib/pushSubscriptions";
import { Bulletin } from "~/models/Bulletin";
import { Camera } from "~/models/Camera";
import { Route } from "~/models/Route";
import { Terminal } from "~/models/Terminal";
import type { NotificationRefreshCapture } from "~/services/notifications/runner";
import { WSF } from "~/typings/wsf";

import { wsfRequest } from "./api";
import { wsfDateToTimestamp } from "./date";
import {
  isRemovedTerminalId,
  purgeRemovedTerminalData,
} from "./removedTerminals";

const VESSELWATCH_BASE =
  "https://wsdot.com/ferries/vesselwatch/terminaldetail.aspx?terminalid=";
export const API_TERMINALS =
  "https://www.wsdot.wa.gov/ferries/api/terminals/rest";
const API_CACHE = `${API_TERMINALS}/cacheflushdate`;
const API_VERBOSE = `${API_TERMINALS}/terminalverbose`;

const MAX_NOTIFICATION_BULLETIN_BYTES = 2 * 1024 * 1024;
const notifiedBulletins = new Set<string>();
let admittedNotificationFlush: number | null = null;
let lastFlushDate: number | null = null;
let lastBulletinSourceUpdatedAt: number | null = null;

export const getBulletinSourceUpdatedAt = (): number | null =>
  lastBulletinSourceUpdatedAt;

// fetch terminal context with canonical bulletin landing links
export const updateTerminals = async (
  options: {
    forceBulletins?: boolean;
    notifications?: NotificationRefreshCapture;
  } = {}
): Promise<boolean> => {
  const capture = options.notifications;
  // defer notifying generation before cache or flush mutation on full capacity
  if (capture && !capture.batchAllowed) {
    return false;
  }
  const cacheFlushDate = wsfDateToTimestamp(
    await wsfRequest<string>(API_CACHE)
  );
  // fresh cache guard
  if (
    cacheFlushDate === (capture ? admittedNotificationFlush : lastFlushDate) &&
    !options.forceBulletins
  ) {
    logger.info("Skipped terminal update; cache flush unchanged");
    return false;
  } else {
    logger.info(`Started terminal update; cache flush ${cacheFlushDate}`);
  }
  const terminals =
    await wsfRequest<WSF.TerminalVerboseResponse[]>(API_VERBOSE);
  // missing terminals guard
  if (!terminals) {
    logger.info("Skipped terminal update; WSF returned no terminals");
    return false;
  }
  // bound total notifying candidate input before mutating public state
  if (
    capture &&
    Buffer.byteLength(JSON.stringify(terminals)) >
      MAX_NOTIFICATION_BULLETIN_BYTES
  ) {
    logger.warn("Terminal notification generation deferred");
    return false;
  }
  purgeRemovedTerminalData();
  const seenAt = Math.floor(Date.now() / 1000);
  const refreshedTerminals: Terminal[] = [];
  const notificationCandidates = new Map<string, SubscribedTerminalPushInput>();
  // terminal refresh
  for (const TerminalData of terminals.filter(
    ({ TerminalID }) => !isRemovedTerminalId(String(TerminalID))
  )) {
    const terminalId = String(TerminalData.TerminalID);
    const terminalSlug =
      getStaticPublicSsrTerminalSlug(terminalId) ?? terminalId;
    const bulletins: Bulletin[] = [];
    // bulletin refresh
    for (const {
      BulletinTitle,
      BulletinText,
      BulletinLastUpdated,
    } of TerminalData.Bulletins) {
      const data = {
        title: BulletinTitle,
        terminalId,
        bodyHTML: BulletinText,
        date: wsfDateToTimestamp(BulletinLastUpdated),
        url: `${process.env.BASE_URL}/${terminalSlug}/alerts`,
      };
      const [bulletin] = Bulletin.getOrUpdate(
        Bulletin.generateIndex(data),
        data
      );
      await bulletin.persistActive(seenAt);
      // public cache creation does not consume notification admission dedupe
      if (capture && !notifiedBulletins.has(bulletin.id)) {
        const candidate = bulletin.notificationCandidate();
        // keep only eligible bounded provider content
        if (candidate) {
          notificationCandidates.set(bulletin.id, {
            ...candidate,
            currentTime: DateTime.fromSeconds(seenAt),
          });
        }
      }
      bulletins.push(bulletin);
    }
    await Bulletin.markInactiveForTerminal(
      terminalId,
      bulletins.map((bulletin) => bulletin.id),
      seenAt
    );
    const data = {
      abbreviation: TerminalData.TerminalAbbrev,
      bulletins: Bulletin.sort(bulletins),
      cameras: Camera.sortByTerminalDisplayOrder(
        Camera.getByTerminalId(terminalId)
      ),
      hasElevator: TerminalData.Elevator,
      hasOverheadLoading: TerminalData.OverheadPassengerLoading,
      hasRestroom: TerminalData.Restroom,
      hasWaitingRoom: TerminalData.WaitingRoom,
      hasFood: TerminalData.FoodService,
      id: terminalId,
      info: {
        ada: TerminalData.AdaInfo,
        airport:
          (TerminalData.AirportInfo ?? "") +
          (TerminalData.AirportShuttleInfo ?? ""),
        bicycle: TerminalData.BikeInfo,
        construction: TerminalData.ConstructionInfo,
        food: TerminalData.FoodServiceInfo,
        lost: TerminalData.LostAndFoundInfo,
        motorcycle: TerminalData.MotorcycleInfo,
        parking:
          (TerminalData.ParkingInfo ?? "") +
          (TerminalData.ParkingShuttleInfo ?? ""),
        security: TerminalData.SecurityInfo,
        train: TerminalData.TrainInfo,
        truck: TerminalData.TruckInfo,
      },
      location: {
        link: TerminalData.MapLink,
        latitude: TerminalData.Latitude,
        longitude: TerminalData.Longitude,
        address: {
          line1: TerminalData.AddressLineOne,
          line2: TerminalData.AddressLineTwo,
          city: TerminalData.City,
          state: TerminalData.State,
          zip: TerminalData.ZipCode,
        },
      },
      name: TerminalData.TerminalName,
      waitTimes: TerminalData.WaitTimes.map(
        ({ RouteName, WaitTimeNotes, WaitTimeLastUpdated }) => ({
          title: RouteName,
          description: WaitTimeNotes,
          time: wsfDateToTimestamp(WaitTimeLastUpdated),
        })
      ),
      terminalUrl: `${VESSELWATCH_BASE}${terminalId}`,
    };

    const [terminal, wasCreated] = Terminal.getOrCreate(terminalId, data);
    // existing terminal guard
    if (!wasCreated) {
      terminal.update(data);
    }
    terminal.save();
    refreshedTerminals.push(terminal);
  }
  refreshedTerminals.forEach((terminal) => {
    // setting routes depends on all the terminals already being cached
    terminal.update({
      mates: Route.getMatesByTerminalId(terminal.id),
      routes: Route.getByTerminalId(terminal.id),
    });
    terminal.save();
  });
  // hand off the still-inert batch only after the refresh operation settles
  if (capture) {
    capture.markers.push(() => {
      admittedNotificationFlush = cacheFlushDate;
      // retain admitted identities through later cache refreshes
      notificationCandidates.forEach((_, id) => notifiedBulletins.add(id));
    });
    // preserve the exact source order and page account devices on the runner
    if (notificationCandidates.size) {
      capture.deliveries.push(async (expiresAt, stillOwned) => {
        // consecutive source bulletins remain ordered within the reservation
        for (const candidate of notificationCandidates.values()) {
          // stop admitting work at ownership loss or expiry
          if (!stillOwned() || expiresAt <= new Date()) {
            return;
          }
          // page recipients without multiplying the reserved batch size
          for await (const message of getSubscribedTerminalPushMessages({
            ...candidate,
            expiresAt,
          })) {
            // no new enqueue after shutdown
            if (!stillOwned()) {
              return;
            }
            await sendPush({ ...message, stillOwned });
          }
        }
      });
    }
  }
  // commit after persistence
  // eslint-disable-next-line require-atomic-updates
  lastFlushDate = cacheFlushDate;
  lastBulletinSourceUpdatedAt = Date.now() / 1000;

  logger.info(
    formatLogBlock("Terminal update complete", [
      {
        heading: "summary",
        lines: [`terminals: ${Object.keys(Terminal.getAll()).length}`],
      },
      {
        heading: "refreshed terminals",
        lines: formatTerminalList(
          refreshedTerminals.map((terminal) => terminal.id)
        ),
      },
    ])
  );
  return true;
};
