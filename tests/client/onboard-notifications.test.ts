import { describe, expect, it } from "vitest";

import {
  getNotificationTripHint,
  type OnboardSailingMatch
} from "../../client/lib/onboardSailing";

describe("onboard sailing notifications", () => {
  const match = {
    departureTerminal: { id: "14" },
    destinationTerminal: { id: "5" },
    distanceMiles: 0,
    etaMinutes: 5,
    progress: 0.5,
    vessel: { id: "7", isAtDock: false, departedTime: 1_780_000_000_251 }
  } as OnboardSailingMatch;

  it("sends only public crossing identity with normalized departure time", () => {
    expect(getNotificationTripHint(match, true)).toEqual({
      arrivalTerminalId: "5",
      departedAt: 1_780_000_000,
      departureTerminalId: "14",
      vesselId: "7"
    });
  });

  it("excludes simulated, tracked and docked input", () => {
    expect(getNotificationTripHint(match, false)).toBeNull();
    expect(
      getNotificationTripHint(
        { ...match, vessel: { ...match.vessel, isAtDock: true } },
        true
      )
    ).toBeNull();
  });
});
