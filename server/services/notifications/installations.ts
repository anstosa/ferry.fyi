import { createHash } from "node:crypto";

import { Op, type Transaction, type WhereOptions } from "sequelize";
import {
  NOTIFICATION_ACCOUNT_DEVICE_LIMIT,
  NOTIFICATION_ACCOUNT_IDLE_MS,
  NOTIFICATION_ANONYMOUS_IDLE_MS,
  type NotificationBindingRequest,
  type NotificationInstallationResponse,
  type NotificationReadyInstallation,
  type NotificationRefreshRequest,
  type NotificationTokenRevisionRequest,
} from "shared/contracts/notifications";

import {
  isApplicationTokenRevoked,
  lockSubjectAuthorization,
} from "~/lib/admin/sessionRevocation";
import { db } from "~/lib/db";
import { NotificationInstallation } from "~/models/Notifications";
import { UserSettings } from "~/models/UserSettings";

import { NotificationError } from "./errors";

const MAX_REVISION = 2_147_483_647;

class InstallationScopeChanged extends Error {}

// digest a high entropy capability or proof nonce
export const notificationDigest = (value: string): string =>
  createHash("sha256").update(value).digest("hex");

// use the configured project within its environment
export const notificationProject = (): string | undefined => {
  const project = process.env.FIREBASE_PROJECT_ID?.trim();
  // accept only a canonical firebase project path segment
  if (!project || !/^[a-z][a-z0-9-]{4,28}[a-z0-9]$/u.test(project)) {
    return undefined;
  }
  // isolate development from production destinations
  if (process.env.NODE_ENV === "development" && !project.endsWith("-dev")) {
    return undefined;
  }
  return project;
};

// compute the applicable device idle cutoff
export const installationExpiresAt = (
  now: Date,
  subject: string | null
): Date =>
  new Date(
    now.getTime() +
      (subject ? NOTIFICATION_ACCOUNT_IDLE_MS : NOTIFICATION_ANONYMOUS_IDLE_MS)
  );

// project installation custody without exposing the destination
const installationSnapshot = (row: NotificationInstallation) => ({
  accountBound: row.subject !== null,
  bindingRevision: row.bindingRevision,
  expiresAtMs: row.expiresAt.getTime(),
  installationId: row.id,
  tokenRevision: row.tokenRevision,
});

// project a verified destination for successful mutations
export const readyInstallation = (
  row: NotificationInstallation
): NotificationReadyInstallation => ({
  ...installationSnapshot(row),
  status: "ready",
});

// distinguish live capability custody from destination readiness
export const isCurrentInstallation = (
  row: NotificationInstallation | undefined | null,
  now: Date
): row is NotificationInstallation =>
  Boolean(
    row &&
    row.expiresAt > now &&
    row.providerProject === notificationProject() &&
    row.targetKind === "fcm-token"
  );

// verify that a live installation has a usable destination
export const isReadyInstallation = (
  row: NotificationInstallation | undefined | null,
  now: Date
): row is NotificationInstallation =>
  isCurrentInstallation(row, now) && row.targetRejectedAt === null;

// share the configured project and current bound destination predicate
export const readyAccountInstallationWhere = (
  subject: string,
  providerProject: string
): WhereOptions => ({
  expiresAt: { [Op.gt]: new Date() },
  providerProject,
  subject,
  targetKind: "fcm-token",
  targetRejectedAt: null,
});

// quarantine only the destination held by the sender's installation lock
export const rejectInstallationTarget = (
  row: NotificationInstallation,
  transaction: Transaction
): Promise<NotificationInstallation> =>
  row.update({ targetRejectedAt: new Date() }, { logging: false, transaction });

// increment a revision with a bounded database integer
export const nextInstallationRevision = (revision: number): number => {
  // avoid wrapping stale revisions
  if (revision >= MAX_REVISION) {
    throw new NotificationError("conflict");
  }
  return revision + 1;
};

// lock subject authorization before locking installations in id order
export const withLockedInstallations = async <T>(
  where: WhereOptions,
  write: (
    rows: NotificationInstallation[],
    transaction: Transaction
  ) => Promise<T>,
  authorization?: { issuedAt: number; subject: string },
  nonBlocking = false
): Promise<T> => {
  // restart with fresh scope when another operation changed ownership
  for (let attempt = 0; attempt < 3; attempt += 1) {
    // release the previous locks before discovering a changed scope
    try {
      return await db.transaction(async (transaction) => {
        // background expansion yields quickly to held sender custody
        if (nonBlocking) {
          await db.query("SET LOCAL lock_timeout = '50ms'", {
            transaction,
            logging: false,
          });
        }
        const readers = {
          logging: false as const,
          order: [["id", "ASC"]] as [string, string][],
          transaction,
          where,
        };
        const observed = await NotificationInstallation.findAll(readers);
        const subjects = new Set(
          observed.flatMap(({ subject }) => (subject ? [subject] : []))
        );
        // include the account requesting a new binding
        if (authorization) {
          subjects.add(authorization.subject);
        }
        // take all applicable account locks in stable byte order
        for (const subject of [...subjects].sort((a, b) =>
          Buffer.compare(Buffer.from(a), Buffer.from(b))
        )) {
          await lockSubjectAuthorization(subject, transaction);
        }
        // verify revocation before acquiring a device lock for account attachment
        if (
          authorization &&
          (await isApplicationTokenRevoked(
            authorization.subject,
            authorization.issuedAt,
            new Date(),
            transaction,
            true
          ))
        ) {
          throw new NotificationError("unauthorized");
        }
        const locked = await NotificationInstallation.findAll({
          ...readers,
          lock: transaction.LOCK.UPDATE,
        });
        // never acquire a newly observed subject while holding a device
        if (
          locked.length !== observed.length ||
          locked.some(
            (row, index) =>
              row.id !== observed[index].id ||
              row.subject !== observed[index].subject
          )
        ) {
          throw new InstallationScopeChanged();
        }
        return write(locked, transaction);
      });
    } catch (error) {
      // retry only a changed ownership snapshot
      if (!(error instanceof InstallationScopeChanged)) {
        throw error;
      }
    }
  }
  throw new NotificationError("conflict");
};

// look up readiness by the installation capability alone
export const getNotificationInstallation = async (
  capabilityDigest: string
): Promise<NotificationInstallationResponse> => {
  const row = await NotificationInstallation.findOne({
    logging: false,
    where: { capabilityDigest },
  });
  // retain the exact generation for recovery, detach and permission revocation
  if (!isCurrentInstallation(row, new Date())) {
    return { status: "unregistered" };
  }
  return row.targetRejectedAt === null
    ? readyInstallation(row)
    : { ...installationSnapshot(row), status: "target-rejected" };
};

// renew only the same verified provider destination
export const refreshNotificationInstallation = (
  capabilityDigest: string,
  request: NotificationRefreshRequest
): Promise<NotificationReadyInstallation> =>
  withLockedInstallations({ capabilityDigest }, async ([row], transaction) => {
    const now = new Date();
    // require a current installation
    if (!isReadyInstallation(row, now)) {
      throw new NotificationError("not_found");
    }
    // renew only the same generation and target
    if (
      row.id !== request.expectedInstallationId ||
      row.tokenRevision !== request.expectedTokenRevision ||
      row.target !== request.target
    ) {
      throw new NotificationError("conflict");
    }
    await row.update(
      { expiresAt: installationExpiresAt(now, row.subject), lastSeenAt: now },
      { logging: false, transaction }
    );
    return readyInstallation(row);
  });

// revoke the installation and its dependent work
export const revokeNotificationInstallation = (
  capabilityDigest: string,
  request: NotificationTokenRevisionRequest
): Promise<void> =>
  withLockedInstallations({ capabilityDigest }, async ([row], transaction) => {
    // preserve repeat safety after a committed revoke
    if (!row) {
      return;
    }
    // protect replaced and rotated registrations
    if (
      row.id !== request.expectedInstallationId ||
      row.tokenRevision !== request.expectedTokenRevision
    ) {
      throw new NotificationError("conflict");
    }
    await row.destroy({ logging: false, transaction });
  });

// bind only a current subject and verified installation
export const bindNotificationInstallation = (
  capabilityDigest: string,
  request: NotificationBindingRequest,
  subject: string,
  issuedAt: number
): Promise<NotificationReadyInstallation> =>
  withLockedInstallations(
    { capabilityDigest },
    async ([row], transaction) => {
      const now = new Date();
      // bind only a ready device
      if (!isReadyInstallation(row, now)) {
        throw new NotificationError("not_found");
      }
      // prevent stale or implicit account transfers
      if (
        row.id !== request.expectedInstallationId ||
        (row.subject && row.subject !== subject) ||
        row.bindingRevision !== request.expectedBindingRevision
      ) {
        throw new NotificationError("conflict");
      }
      // refresh an existing association without invalidating its queued work
      if (row.subject === subject) {
        await row.update(
          { expiresAt: installationExpiresAt(now, subject), lastSeenAt: now },
          { logging: false, transaction }
        );
        return readyInstallation(row);
      }
      const count = await NotificationInstallation.count({
        logging: false,
        transaction,
        where: {
          expiresAt: { [Op.gt]: now },
          providerProject: row.providerProject,
          subject,
        },
      });
      // bound the account fanout
      if (count >= NOTIFICATION_ACCOUNT_DEVICE_LIMIT) {
        throw new NotificationError("device_limit");
      }
      await UserSettings.findOrCreate({
        defaults: { appMetadata: {}, favoriteRouteIds: [], subject },
        logging: false,
        transaction,
        where: { subject },
      });
      await row.update(
        {
          bindingRevision: nextInstallationRevision(row.bindingRevision),
          expiresAt: installationExpiresAt(now, subject),
          lastSeenAt: now,
          subject,
        },
        { logging: false, transaction }
      );
      return readyInstallation(row);
    },
    { issuedAt, subject }
  );

// revoke account eligibility while retaining an independent trip
const detachInstallation = async (
  row: NotificationInstallation,
  transaction: Transaction
): Promise<void> => {
  await row.update(
    {
      bindingRevision: nextInstallationRevision(row.bindingRevision),
      expiresAt: new Date(
        Math.min(
          row.expiresAt.getTime(),
          installationExpiresAt(row.lastSeenAt, null).getTime()
        )
      ),
      subject: null,
    },
    { logging: false, transaction }
  );
};

// commit detachment before the client changes its account
export const detachNotificationInstallation = (
  capabilityDigest: string,
  request: NotificationBindingRequest
): Promise<void> =>
  withLockedInstallations({ capabilityDigest }, async ([row], transaction) => {
    // a missing installation has no account scope
    if (!row) {
      return;
    }
    // stale requests cannot detach a replacement installation
    if (row.id !== request.expectedInstallationId) {
      throw new NotificationError("conflict");
    }
    // an already advanced empty binding has fenced the old request
    if (!row.subject && row.bindingRevision > request.expectedBindingRevision) {
      return;
    }
    // stale requests cannot detach a new account binding
    if (row.bindingRevision !== request.expectedBindingRevision) {
      throw new NotificationError("conflict");
    }
    // fence an initial bind that could still be in flight
    if (row.subject) {
      await detachInstallation(row, transaction);
    } else {
      await row.update(
        { bindingRevision: nextInstallationRevision(row.bindingRevision) },
        { logging: false, transaction }
      );
    }
  });

// acquire account device locks in the shared order
const lockAccountInstallations = (
  subject: string,
  transaction: Transaction
): Promise<NotificationInstallation[]> =>
  NotificationInstallation.findAll({
    lock: transaction.LOCK.UPDATE,
    logging: false,
    order: [["id", "ASC"]],
    transaction,
    where: { subject },
  });

// detach every account device under the caller's authorization lock
export const detachAccountNotificationInstallations = async (
  subject: string,
  transaction: Transaction
): Promise<void> => {
  const devices = await lockAccountInstallations(subject, transaction);
  // invalidate each binding while retaining its anonymous trip
  for (const device of devices) {
    await detachInstallation(device, transaction);
  }
};

// retire account devices and their dependent trips before settings deletion
export const retireAccountNotificationInstallations = async (
  subject: string,
  transaction: Transaction
): Promise<void> => {
  const devices = await lockAccountInstallations(subject, transaction);
  // remove all dependent work within the same deletion transaction
  for (const device of devices) {
    await device.destroy({ logging: false, transaction });
  }
};

// retire bounded expired registrations through the same owner and device custody
export const sweepExpiredNotificationInstallations =
  async (): Promise<void> => {
    const expired = await NotificationInstallation.findAll({
      attributes: ["id"],
      limit: 32,
      logging: false,
      order: [
        ["expiresAt", "ASC"],
        ["id", "ASC"],
      ],
      where: { expiresAt: { [Op.lte]: new Date() } },
    });
    // do not let one provider-held registration stall unrelated cleanup
    for (const { id } of expired) {
      await withLockedInstallations(
        { id },
        async ([device], transaction) => {
          // a current refresh or binding can have renewed the selected row
          if (device && device.expiresAt <= new Date()) {
            await device.destroy({ logging: false, transaction });
          }
        },
        undefined,
        true
      ).catch((error: unknown) => {
        // retry contended devices on a later notifying refresh
        if (
          (error as { original?: { code?: string } } | null)?.original?.code !==
          "55P03"
        ) {
          throw error;
        }
      });
    }
  };
