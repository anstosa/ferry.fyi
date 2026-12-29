import { type DataType, DataTypes, Model } from "sequelize";
import {
  NOTIFICATION_TARGET_MAX_LENGTH,
  type NotificationCrossingPhase,
  type NotificationPlatform,
  type NotificationTargetKind,
  type NotificationTripState,
} from "shared/contracts/notifications";

import { db } from "~/lib/db";

// map fields with required storage
const required = (type: DataType) => ({ allowNull: false, type });

// map server-generated primary keys
const generatedId = () => ({
  ...required(DataTypes.UUID),
  defaultValue: DataTypes.UUIDV4,
  primaryKey: true,
});

// map provider destination storage
const destinationFields = () => ({
  capabilityDigest: required(DataTypes.STRING(64)),
  platform: required(DataTypes.STRING(16)),
  providerProject: required(DataTypes.STRING(128)),
  target: required(DataTypes.STRING(NOTIFICATION_TARGET_MAX_LENGTH)),
  targetKind: required(DataTypes.STRING(16)),
});

// map the public crossing identity
const crossingFields = () => ({
  arrivalTerminalId: required(DataTypes.STRING(10)),
  departureTerminalId: required(DataTypes.STRING(10)),
  scheduledDepartureAt: required(DataTypes.DATE),
  serviceDate: required(DataTypes.DATEONLY),
  vesselId: required(DataTypes.STRING(10)),
});

// verified target and independent account binding
export class NotificationInstallation extends Model {
  declare id: string;
  declare capabilityDigest: string;
  declare platform: NotificationPlatform;
  declare providerProject: string;
  declare target: string;
  declare targetKind: NotificationTargetKind;
  declare targetRejectedAt: Date | null;
  declare subject: string | null;
  declare tokenRevision: number;
  declare bindingRevision: number;
  declare lastSeenAt: Date;
  declare expiresAt: Date;
}

NotificationInstallation.init(
  {
    id: generatedId(),
    ...destinationFields(),
    targetRejectedAt: DataTypes.DATE,
    subject: DataTypes.STRING(255),
    tokenRevision: { ...required(DataTypes.INTEGER), defaultValue: 1 },
    bindingRevision: { ...required(DataTypes.INTEGER), defaultValue: 1 },
    lastSeenAt: required(DataTypes.DATE),
    expiresAt: required(DataTypes.DATE),
  },
  {
    sequelize: db,
    modelName: "NotificationInstallation",
    tableName: "NotificationInstallations",
  }
);

// time-limited proof of destination receipt
export class NotificationRegistrationChallenge extends Model {
  declare id: string;
  declare capabilityDigest: string;
  declare nonceDigest: string;
  declare platform: NotificationPlatform;
  declare providerProject: string;
  declare target: string;
  declare targetKind: NotificationTargetKind;
  declare installationId: string | null;
  declare expectedTokenRevision: number | null;
  declare confirmedInstallationId: string | null;
  declare failure: "paused" | "unavailable" | null;
  declare consumedAt: Date | null;
  declare expiresAt: Date;
  declare createdAt: Date;
}

NotificationRegistrationChallenge.init(
  {
    id: { ...required(DataTypes.UUID), primaryKey: true },
    ...destinationFields(),
    nonceDigest: required(DataTypes.STRING(64)),
    installationId: DataTypes.UUID,
    expectedTokenRevision: DataTypes.INTEGER,
    confirmedInstallationId: DataTypes.UUID,
    failure: DataTypes.STRING(16),
    consumedAt: DataTypes.DATE,
    expiresAt: required(DataTypes.DATE),
  },
  {
    sequelize: db,
    modelName: "NotificationRegistrationChallenge",
    tableName: "NotificationRegistrationChallenges",
  }
);

// bind one detected trip to an installation
export class NotificationCurrentTrip extends Model {
  declare id: string;
  declare installationId: string;
  declare crossingKey: string;
  declare serviceDate: string;
  declare scheduledDepartureAt: Date;
  declare vesselId: string;
  declare departureTerminalId: string;
  declare arrivalTerminalId: string;
  declare departedAt: Date;
  declare lastUnderwaySourceAt: Date;
  declare state: NotificationTripState;
  declare expiresAt: Date;
}

NotificationCurrentTrip.init(
  {
    id: generatedId(),
    installationId: required(DataTypes.UUID),
    crossingKey: required(DataTypes.STRING(160)),
    ...crossingFields(),
    departedAt: required(DataTypes.DATE),
    lastUnderwaySourceAt: required(DataTypes.DATE),
    state: { ...required(DataTypes.STRING(16)), defaultValue: "active" },
    expiresAt: required(DataTypes.DATE),
  },
  {
    sequelize: db,
    modelName: "NotificationCurrentTrip",
    tableName: "NotificationCurrentTrips",
    indexes: [
      {
        name: "notification_active_trip_source",
        fields: ["vesselId", "departedAt", "expiresAt"],
        where: { state: "active" },
      },
    ],
  }
);

// distinguish persisted instances of a reusable follow rule id
export class NotificationFollowRuleRevision extends Model {
  declare id: string;
  declare subject: string;
  declare ruleIdDigest: string;
}

NotificationFollowRuleRevision.init(
  {
    id: generatedId(),
    subject: required(DataTypes.STRING(255)),
    ruleIdDigest: required(DataTypes.STRING(64)),
  },
  {
    sequelize: db,
    modelName: "NotificationFollowRuleRevision",
    tableName: "NotificationFollowRuleRevisions",
    updatedAt: false,
  }
);

// stage public observations before recipient expansion
export class NotificationDuePhase extends Model {
  declare crossingKey: string;
  declare phase: NotificationCrossingPhase;
  declare serviceDate: string;
  declare scheduledDepartureAt: Date;
  declare vesselId: string;
  declare departureTerminalId: string;
  declare arrivalTerminalId: string;
  declare departedAt: Date | null;
  declare estimatedArrivalAt: Date | null;
  declare observedAt: Date;
  declare sourceObservedAt: Date | null;
  declare publicUnderwayAt: Date | null;
  declare explicitEligible: boolean;
  declare automaticEligible: boolean;
  declare ruleCursor: string | null;
  declare tripCursor: string | null;
  declare expiresAt: Date;
}

NotificationDuePhase.init(
  {
    crossingKey: { ...required(DataTypes.STRING(160)), primaryKey: true },
    phase: { ...required(DataTypes.STRING(24)), primaryKey: true },
    ...crossingFields(),
    departedAt: DataTypes.DATE,
    estimatedArrivalAt: DataTypes.DATE,
    observedAt: required(DataTypes.DATE),
    sourceObservedAt: DataTypes.DATE,
    publicUnderwayAt: DataTypes.DATE,
    explicitEligible: { ...required(DataTypes.BOOLEAN), defaultValue: false },
    automaticEligible: { ...required(DataTypes.BOOLEAN), defaultValue: false },
    ruleCursor: DataTypes.UUID,
    tripCursor: DataTypes.UUID,
    expiresAt: required(DataTypes.DATE),
  },
  {
    sequelize: db,
    modelName: "NotificationDuePhase",
    tableName: "NotificationDuePhases",
  }
);

// record fanout progress for one follow rule instance
export class NotificationPhaseExpansion extends Model {
  declare crossingKey: string;
  declare phase: NotificationCrossingPhase;
  declare ruleRevisionId: string;
  declare deviceCursor: string | null;
  declare state: "pending" | "complete" | "expired";
}

NotificationPhaseExpansion.init(
  {
    crossingKey: { ...required(DataTypes.STRING(160)), primaryKey: true },
    phase: { ...required(DataTypes.STRING(24)), primaryKey: true },
    ruleRevisionId: { ...required(DataTypes.UUID), primaryKey: true },
    deviceCursor: DataTypes.UUID,
    state: { ...required(DataTypes.STRING(16)), defaultValue: "pending" },
  },
  {
    sequelize: db,
    modelName: "NotificationPhaseExpansion",
    tableName: "NotificationPhaseExpansions",
  }
);

export type NotificationDeliveryState =
  | "pending"
  | "claimed"
  | "admitted"
  | "accepted"
  | "failed"
  | "paused"
  | "unavailable"
  | "expired"
  | "not_submitted"
  | "cancelled"
  | "unknown";

// deduplicate the same phase across eligible origins
export class NotificationDeliveryIntent extends Model {
  declare id: string;
  declare installationId: string;
  declare crossingKey: string;
  declare phase: NotificationCrossingPhase;
  declare tripId: string | null;
  declare expectedTokenRevision: number;
  declare state: NotificationDeliveryState;
  declare claimId: string | null;
  declare claimExpiresAt: Date | null;
  declare admittedAt: Date | null;
  declare attemptCount: number;
  declare retryAt: Date;
  declare expiresAt: Date;
}

NotificationDeliveryIntent.init(
  {
    id: generatedId(),
    installationId: required(DataTypes.UUID),
    crossingKey: required(DataTypes.STRING(160)),
    phase: required(DataTypes.STRING(24)),
    tripId: DataTypes.UUID,
    expectedTokenRevision: required(DataTypes.INTEGER),
    state: { ...required(DataTypes.STRING(16)), defaultValue: "pending" },
    claimId: DataTypes.UUID,
    claimExpiresAt: DataTypes.DATE,
    admittedAt: DataTypes.DATE,
    attemptCount: { ...required(DataTypes.INTEGER), defaultValue: 0 },
    retryAt: { ...required(DataTypes.DATE), defaultValue: DataTypes.NOW },
    expiresAt: required(DataTypes.DATE),
  },
  {
    sequelize: db,
    modelName: "NotificationDeliveryIntent",
    tableName: "NotificationDeliveryIntents",
  }
);

// revoke each explicit origin independently
export class NotificationDeliveryOrigin extends Model {
  declare intentId: string;
  declare ruleRevisionId: string;
  declare bindingRevision: number;
}

NotificationDeliveryOrigin.init(
  {
    intentId: { ...required(DataTypes.UUID), primaryKey: true },
    ruleRevisionId: { ...required(DataTypes.UUID), primaryKey: true },
    bindingRevision: required(DataTypes.INTEGER),
  },
  {
    sequelize: db,
    modelName: "NotificationDeliveryOrigin",
    tableName: "NotificationDeliveryOrigins",
    updatedAt: false,
  }
);
