import { describe, expect, it } from "vitest";

import {
  FARE_COLLECTION_POLICY,
  FARE_POLICY_REVIEWED_AT,
  FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION,
  FARE_POLICY_REVIEWED_BY,
  validateFareCollectionPolicy,
} from "../../shared/lib/fareCollectionPolicy";

describe("fare collection policy", () => {
  const now = new Date("2026-07-20T20:51:40.000Z");
  const reviewed = FARE_COLLECTION_POLICY.map((entry) => ({
    ...entry,
    reviewedAt: now.toISOString(),
    reviewedBy: "test",
    reviewedForCacheFlushGeneration: "generation-1",
  }));

  it("covers every ordered two-terminal route direction", () => {
    expect(FARE_COLLECTION_POLICY).toHaveLength(38);
    expect(
      new Set(
        FARE_COLLECTION_POLICY.map(
          (p) => `${p.departingTerminalId}:${p.arrivingTerminalId}`
        )
      ).size
    ).toBe(38);
    expect(FARE_COLLECTION_POLICY).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          departingTerminalId: "16",
          arrivingTerminalId: "21",
          sourceUrl: expect.stringMatching(
            /^https:\/\/www\.wsdot\.wa\.gov\/ferries\/api\/fares\/rest\/terminalcombo\/\d{4}-\d{2}-\d{2}\/16\/21$/
          ),
        }),
        expect.objectContaining({
          departingTerminalId: "22",
          arrivingTerminalId: "20",
          sourceUrl: expect.stringMatching(
            /^https:\/\/www\.wsdot\.wa\.gov\/ferries\/api\/fares\/rest\/terminalcombo\/\d{4}-\d{2}-\d{2}\/22\/20$/
          ),
        }),
      ])
    );
    for (const entry of FARE_COLLECTION_POLICY) {
      expect(entry.sourceUrl).not.toContain("apiaccesscode");
      expect(entry.reviewedAt).toBe(FARE_POLICY_REVIEWED_AT);
      expect(entry.reviewedBy).toBe(FARE_POLICY_REVIEWED_BY);
      expect(entry.reviewedForCacheFlushGeneration).toBe(
        FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION
      );
    }
  });

  it("keeps reviewed route policy valid years later and across cache generations", () => {
    // compare the audit instant with a much later wall-clock instant
    const auditTime = new Date(FARE_POLICY_REVIEWED_AT);
    const yearsLater = new Date("2036-11-30T19:50:53.152Z");
    expect(
      validateFareCollectionPolicy(
        FARE_COLLECTION_POLICY,
        "16",
        "21",
        FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION,
        auditTime
      )
    ).toMatchObject({ ok: true });
    expect(
      validateFareCollectionPolicy(
        FARE_COLLECTION_POLICY,
        "16",
        "21",
        "generation-2",
        yearsLater
      )
    ).toMatchObject({ ok: true });
  });

  it("still requires a live generation and valid reviewed timestamp", () => {
    expect(
      validateFareCollectionPolicy(
        FARE_COLLECTION_POLICY,
        "16",
        "21",
        null,
        new Date("2036-11-30T19:50:53.152Z")
      )
    ).toEqual({
      ok: false,
      errors: ["Fare policy is not recently audited."],
    });
    const invalidReview = FARE_COLLECTION_POLICY.map((entry) => ({
      ...entry,
      reviewedAt: "not-a-date",
    }));
    expect(
      validateFareCollectionPolicy(
        invalidReview,
        "16",
        "21",
        "generation-2",
        new Date("2036-11-30T19:50:53.152Z")
      )
    ).toEqual({
      ok: false,
      errors: ["Fare policy is not recently audited."],
    });
  });

  it("requires a no-fare explanation and independently evaluates reverse directions", () => {
    expect(
      validateFareCollectionPolicy(reviewed, "21", "16", "generation-1", now)
    ).toMatchObject({ ok: true, value: { fareCollected: false } });
    expect(
      validateFareCollectionPolicy(reviewed, "16", "21", "generation-1", now)
    ).toMatchObject({ ok: true, value: { fareCollected: true } });
  });

  it("uses the audited WSDOT no-fare wording only for no-fare directions", () => {
    expect(
      FARE_COLLECTION_POLICY.find(
        (entry) =>
          entry.departingTerminalId === "21" &&
          entry.arrivingTerminalId === "16"
      )
    ).toMatchObject({
      fareCollected: false,
      noFareMessage: "No fares are collected at Tahlequah.",
    });
    for (const [departingTerminalId, arrivingTerminalId] of [
      ["22", "9"],
      ["22", "20"],
    ]) {
      expect(
        FARE_COLLECTION_POLICY.find(
          (entry) =>
            entry.departingTerminalId === departingTerminalId &&
            entry.arrivingTerminalId === arrivingTerminalId
        )
      ).toMatchObject({
        fareCollected: false,
        noFareMessage: "No fares are collected at Vashon Island.",
      });
    }
    expect(
      FARE_COLLECTION_POLICY.filter((entry) => !entry.fareCollected)
    ).toHaveLength(13);
    // every no-fare result retains its direction-specific official citation
    for (const entry of FARE_COLLECTION_POLICY.filter(
      (policy) => !policy.fareCollected
    )) {
      expect(entry.noFareSourceUrl).toBe(entry.sourceUrl);
    }
  });

  // verify one newly audited opposite-direction collection pair
  it("does not apply Lopez departure fares to the reverse Orcas departure", () => {
    const auditTime = new Date(FARE_POLICY_REVIEWED_AT);
    expect(
      validateFareCollectionPolicy(
        FARE_COLLECTION_POLICY,
        "15",
        "13",
        "generation-2",
        auditTime
      )
    ).toMatchObject({
      ok: true,
      value: {
        fareCollected: false,
        noFareMessage: "No fares are collected at Orcas Island.",
      },
    });
    expect(
      validateFareCollectionPolicy(
        FARE_COLLECTION_POLICY,
        "13",
        "15",
        "generation-2",
        auditTime
      )
    ).toMatchObject({ ok: true, value: { fareCollected: true } });
  });
});
