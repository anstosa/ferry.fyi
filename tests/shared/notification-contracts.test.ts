import { describe, expect, it } from "vitest";

import {
  NOTIFICATION_MAX_BODY_BYTES,
  NOTIFICATION_TARGET_MAX_LENGTH
} from "../../shared/contracts/notifications";
import {
  isNotificationCapability,
  parseNotificationBindingRequest,
  parseNotificationChallengeRequest,
  parseNotificationConfirmRequest,
  parseNotificationRefreshRequest,
  parseNotificationTokenRevisionRequest,
  parseNotificationTripHint,
  parseNotificationTripRequest,
  parseNotificationTripStopRequest
} from "../../shared/lib/notificationContracts";

const attemptId = "178d480f-4796-4bde-b7b0-6dbfc497583a";
const expectedInstallationId = "1be05490-8e40-495e-9ede-d33c5de54807";
const challenge = { attemptId, platform: "web", target: "synthetic:target" };
const tripHint = {
  arrivalTerminalId: "5",
  departedAt: 1_798_400_000,
  departureTerminalId: "7",
  vesselId: "36"
};

// exercise the cross-platform request boundary
describe("notification request contracts", () => {
  // permit bounded sdk targets without exposing the sender
  it("accepts initial setup and exact rotation without caller message data", () => {
    expect(parseNotificationChallengeRequest(challenge)).toEqual(challenge);
    const rotation = {
      ...challenge,
      expectedInstallationId,
      expectedTokenRevision: 2,
      platform: "ios"
    };
    expect(parseNotificationChallengeRequest(rotation)).toEqual(rotation);
    expect(
      parseNotificationChallengeRequest({
        ...challenge,
        expectedInstallationId
      })
    ).toBeNull();
    expect(
      parseNotificationChallengeRequest({
        ...challenge,
        expectedTokenRevision: 2
      })
    ).toBeNull();
    expect(
      parseNotificationChallengeRequest({ ...challenge, project: "foreign" })
    ).toBeNull();
    expect(
      parseNotificationChallengeRequest({ ...challenge, title: "external" })
    ).toBeNull();
    expect(
      parseNotificationChallengeRequest({
        ...challenge,
        expectedTokenRevision: undefined
      })
    ).toBeNull();
  });

  // assert body limits include normal json escaping
  it("bounds opaque targets and rejects noncanonical request identifiers", () => {
    const escaped = {
      ...challenge,
      target: "\\".repeat(NOTIFICATION_TARGET_MAX_LENGTH)
    };
    expect(Buffer.byteLength(JSON.stringify(escaped))).toBeLessThanOrEqual(
      NOTIFICATION_MAX_BODY_BYTES
    );
    expect(parseNotificationChallengeRequest(escaped)).toEqual(escaped);
    expect(
      parseNotificationChallengeRequest({
        ...escaped,
        target: `${escaped.target}x`
      })
    ).toBeNull();
    expect(
      parseNotificationChallengeRequest({ ...challenge, target: "a\n" })
    ).toBeNull();
    expect(
      parseNotificationChallengeRequest({
        ...challenge,
        attemptId: `${attemptId}\n`
      })
    ).toBeNull();
    expect(
      parseNotificationChallengeRequest(Object.create(challenge))
    ).toBeNull();
  });

  // compare only canonical secret encodings
  it("requires canonical 32-byte credentials and an exact receipt body", () => {
    const nonce = Buffer.alloc(32, 255).toString("base64url");
    const noncanonical = `${nonce.slice(0, -1)}9`;
    expect(isNotificationCapability(nonce)).toBe(true);
    expect(isNotificationCapability(noncanonical)).toBe(false);
    expect(isNotificationCapability(`${nonce}=`)).toBe(false);
    expect(isNotificationCapability(`${nonce}\n`)).toBe(false);
    expect(parseNotificationConfirmRequest({ attemptId, nonce })).toEqual({
      attemptId,
      nonce
    });
    expect(
      parseNotificationConfirmRequest({ attemptId, nonce, target: "other" })
    ).toBeNull();
  });

  // require a generation and a numeric revision independently
  it("requires numeric revisions for installation and account mutations", () => {
    const token = { expectedInstallationId, expectedTokenRevision: 1 };
    const target = { ...token, target: "synthetic" };
    const binding = { expectedInstallationId, expectedBindingRevision: 1 };
    expect(parseNotificationTokenRevisionRequest(token)).toEqual(token);
    expect(parseNotificationRefreshRequest(target)).toEqual(target);
    expect(parseNotificationBindingRequest(binding)).toEqual(binding);
    expect(
      parseNotificationBindingRequest({ expectedBindingRevision: 1 })
    ).toBeNull();
    expect(
      parseNotificationBindingRequest({
        ...binding,
        expectedInstallationId: "old"
      })
    ).toBeNull();
    expect(
      parseNotificationBindingRequest({
        ...binding,
        expectedBindingRevision: 2 ** 31
      })
    ).toBeNull();
    expect(
      parseNotificationTokenRevisionRequest({
        ...token,
        expectedTokenRevision: 0
      })
    ).toBeNull();
    expect(
      parseNotificationRefreshRequest({ ...target, expectedTokenRevision: "3" })
    ).toBeNull();
  });

  // exclude private location and ambiguous crossing hints
  it("accepts only public directed trip hints and a trip-specific stop", () => {
    expect(parseNotificationTripHint(tripHint)).toEqual(tripHint);
    expect(parseNotificationTripRequest(tripHint)).toBeNull();
    const enrollment = { ...tripHint, expectedInstallationId };
    expect(parseNotificationTripRequest(enrollment)).toEqual(enrollment);
    expect(
      parseNotificationTripRequest({ ...enrollment, latitude: 48 })
    ).toBeNull();
    expect(
      parseNotificationTripRequest({ ...enrollment, vesselId: "036" })
    ).toBeNull();
    expect(
      parseNotificationTripRequest({ ...enrollment, arrivalTerminalId: "7" })
    ).toBeNull();
    expect(
      parseNotificationTripRequest({
        ...enrollment,
        departedAt: tripHint.departedAt * 1000
      })
    ).toBeNull();
    expect(parseNotificationTripStopRequest({ tripId: attemptId })).toEqual({
      tripId: attemptId
    });
    expect(parseNotificationTripStopRequest({ vesselId: "36" })).toBeNull();
  });
});
