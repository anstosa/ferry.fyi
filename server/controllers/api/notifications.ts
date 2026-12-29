import {
  type Request,
  type RequestHandler,
  type Response,
  Router,
} from "express";
import { NOTIFICATION_CAPABILITY_HEADER } from "shared/contracts/notifications";
import {
  isNotificationCapability,
  parseNotificationBindingRequest,
  parseNotificationChallengeRequest,
  parseNotificationConfirmRequest,
  parseNotificationRefreshRequest,
  parseNotificationTokenRevisionRequest,
  parseNotificationTripRequest,
  parseNotificationTripStopRequest,
} from "shared/lib/notificationContracts";

import { applyApiErrorHeaders } from "~/lib/httpApiPolicy";
import {
  enrollNotificationTrip,
  stopNotificationTrip,
} from "~/services/notifications/currentTrip";
import {
  NotificationError,
  notificationErrorStatus,
  NotificationProofFailure,
} from "~/services/notifications/errors";
import {
  bindNotificationInstallation,
  detachNotificationInstallation,
  getNotificationInstallation,
  notificationDigest,
  refreshNotificationInstallation,
  revokeNotificationInstallation,
} from "~/services/notifications/installations";
import {
  confirmNotificationRegistration,
  startNotificationRegistration,
} from "~/services/notifications/registration";

import { requireAuth } from "./auth";

export const notificationsRouter = Router();

// protect private headers before route authentication
notificationsRouter.use((_request, response, next) => {
  applyApiErrorHeaders(response);
  next();
});

// require a closed notification request body
const parseBody = <T>(
  request: Request,
  parse: (body: unknown) => T | null
): T => {
  const body = parse(request.body);
  // reject malformed input before storage or provider work
  if (!body) {
    throw new NotificationError("invalid_request");
  }
  return body;
};

// apply the same device boundary to every notification operation
const deviceRequest =
  (
    handler: (
      request: Request,
      response: Response,
      capabilityDigest: string
    ) => Promise<void>
  ): RequestHandler =>
  async (request, response) => {
    const capability = request.get(NOTIFICATION_CAPABILITY_HEADER);
    // reject missing or malformed installation credentials
    if (!isNotificationCapability(capability)) {
      response.status(401).send({ error: "unauthorized" });
      return;
    }
    // keep state and provider details out of request failures
    try {
      await handler(request, response, notificationDigest(capability));
    } catch (error) {
      // distinguish recorded no-send results from generic outages
      if (error instanceof NotificationProofFailure) {
        response.status(503).send({
          error: error.error,
          proofDisposition: "not-submitted",
          retryAtMs: error.retryAtMs,
        });
        return;
      }
      const code =
        error instanceof NotificationError ? error.error : "unavailable";
      response.status(notificationErrorStatus[code]).send({ error: code });
    }
  };

// start a bounded setup proof for this installation
notificationsRouter.post(
  "/registration-challenges",
  deviceRequest(async (request, response, capabilityDigest) => {
    const registration = await startNotificationRegistration(
      capabilityDigest,
      parseBody(request, parseNotificationChallengeRequest),
      request.ip ?? "unknown"
    );
    response
      .status(registration.status === "ready" ? 200 : 202)
      .send(registration);
  })
);

// confirm the nonce returned by the receiving installation
notificationsRouter.post(
  "/registration-challenges/confirm",
  deviceRequest(async (request, response, capabilityDigest) => {
    response.send(
      await confirmNotificationRegistration(
        capabilityDigest,
        parseBody(request, parseNotificationConfirmRequest)
      )
    );
  })
);

// expose only the readiness of the requesting installation
notificationsRouter.get(
  "/installation",
  deviceRequest(async (_request, response, capabilityDigest) => {
    response.send(await getNotificationInstallation(capabilityDigest));
  })
);

// renew the exact verified destination
notificationsRouter.put(
  "/installation",
  deviceRequest(async (request, response, capabilityDigest) => {
    response.send(
      await refreshNotificationInstallation(
        capabilityDigest,
        parseBody(request, parseNotificationRefreshRequest)
      )
    );
  })
);

// revoke this installation and its temporary trip
notificationsRouter.delete(
  "/installation",
  deviceRequest(async (request, response, capabilityDigest) => {
    await revokeNotificationInstallation(
      capabilityDigest,
      parseBody(request, parseNotificationTokenRevisionRequest)
    );
    response.status(204).end();
  })
);

// attach only the currently authenticated account
notificationsRouter.put(
  "/account",
  requireAuth,
  deviceRequest(async (request, response, capabilityDigest) => {
    const { iat, sub } = response.locals.user;
    response.send(
      await bindNotificationInstallation(
        capabilityDigest,
        parseBody(request, parseNotificationBindingRequest),
        sub,
        iat
      )
    );
  })
);

// detach by device authority even after local authentication has ended
notificationsRouter.delete(
  "/account",
  deviceRequest(async (request, response, capabilityDigest) => {
    await detachNotificationInstallation(
      capabilityDigest,
      parseBody(request, parseNotificationBindingRequest)
    );
    response.status(204).end();
  })
);

// continue only a verified public crossing on the detecting device
notificationsRouter.put(
  "/current-trip",
  deviceRequest(async (request, response, capabilityDigest) => {
    response.send(
      await enrollNotificationTrip(
        capabilityDigest,
        parseBody(request, parseNotificationTripRequest)
      )
    );
  })
);

// stop the exact current trip without changing account alerts
notificationsRouter.delete(
  "/current-trip",
  deviceRequest(async (request, response, capabilityDigest) => {
    await stopNotificationTrip(
      capabilityDigest,
      parseBody(request, parseNotificationTripStopRequest)
    );
    response.status(204).end();
  })
);
