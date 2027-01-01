import { describe, expect, expectTypeOf, it } from "vitest";

import type { JsonObject, JsonValue } from "../../shared/contracts/json";
import {
  type PublicApiOperation,
  publicApiOperations,
} from "../../shared/contracts/publicApiOperations";
import type {
  AccountDeletionPayload,
  AccountDeletionResult,
  CurrentUser,
  UserMetadata,
  UserUpdatePayload,
} from "../../shared/contracts/user";
import {
  getHowManyBoatsSeoMetadata,
  getLeaderboardsSeoMetadata,
  getNotFoundSeoMetadata,
  getRouteSeoMetadata,
  getSeoMetadata,
  getSeoSchema,
  getTerminalLeaderboardSeoMetadata,
  getTerminalSeoMetadata,
  getVesselLeaderboardSeoMetadata,
  type SeoMetadata,
} from "../../shared/lib/seo";

// recognize the recursive transport domain at runtime
const isJsonValue = (value: unknown): value is JsonValue => {
  // accept JSON scalars
  if (
    value === null ||
    typeof value === "boolean" ||
    typeof value === "string"
  ) {
    return true;
  }
  // accept finite JSON numbers
  if (typeof value === "number") {
    return Number.isFinite(value);
  }
  // recurse through JSON arrays
  if (Array.isArray(value)) {
    return value.every(isJsonValue);
  }
  // reject non-object values
  if (typeof value !== "object") {
    return false;
  }
  return Object.values(value).every(isJsonValue);
};

describe("backend recursive JSON contracts", () => {
  // preserve open Auth0 metadata without opaque unknown values
  it("models recursively JSON-compatible open account metadata", () => {
    const metadata: UserMetadata = {
      feature: { enabled: true, revisions: [1, 2, null] },
    };
    const user: CurrentUser = {
      custom_auth0_claim: { nested: ["value"] },
      user_id: "auth0|person",
      user_metadata: metadata,
    };

    expect(isJsonValue(user.custom_auth0_claim)).toBe(true);
    expect(isJsonValue(user.user_metadata)).toBe(true);
    expectTypeOf<UserMetadata>().toMatchTypeOf<JsonObject>();
  });

  // keep sanitized input and deletion output contracts closed
  it("keeps account mutation contracts distinct from open user output", () => {
    const update: UserUpdatePayload = { favoriteRouteIds: ["5", "14"] };
    const deletion: AccountDeletionPayload = { confirmation: "DELETE" };
    const result: AccountDeletionResult = { status: "complete" };

    expect(update).toEqual({ favoriteRouteIds: ["5", "14"] });
    expect(deletion).toEqual({ confirmation: "DELETE" });
    expect(result).toEqual({ status: "complete" });
  });

  // lock the source-owned request example data without changing identity
  it("retains all 25 public operations and concrete JSON request examples", () => {
    const operations: readonly PublicApiOperation[] = publicApiOperations;
    // select operations with source-owned examples
    const operationsWithExamples = operations.filter(
      (
        operation
      ): operation is PublicApiOperation & {
        requestExample: JsonObject;
      } => operation.requestExample !== undefined
    );
    // retain only canonical example evidence
    const requestExamples = operationsWithExamples.map(
      ({ operationId, requestExample }) => ({
        operationId,
        requestExample,
      })
    );

    expect(publicApiOperations).toHaveLength(25);
    expect(requestExamples).toEqual([
      {
        operationId: "suggestStartingAddress",
        requestExample: { input: "Seattle" },
      },
      {
        operationId: "recommendSailing",
        requestExample: {
          arrivingTerminalId: "5",
          bufferMinutes: 5,
          departingTerminalId: "14",
          mode: "walk",
          origin: { address: "Mukilteo, WA", kind: "address" },
        },
      },
      {
        operationId: "resendCurrentEmailVerification",
        requestExample: {},
      },
      {
        operationId: "deleteCurrentUser",
        requestExample: { confirmation: "DELETE" },
      },
    ]);
    // validate every concrete example recursively
    const examplesAreJson = requestExamples.every(({ requestExample }) =>
      isJsonValue(requestExample)
    );
    expect(examplesAreJson).toBe(true);
  });

  // cover every shared SEO constructor's JSON-LD output
  it("keeps constructed SEO schemas in the recursive JSON domain", () => {
    const terminal = { mates: [{}], name: "Seattle", slug: "seattle" };
    const mate = { name: "Bainbridge Island", slug: "bainbridge" };
    const metadata: SeoMetadata[] = [
      getSeoMetadata("/"),
      getNotFoundSeoMetadata(),
      getTerminalSeoMetadata(terminal),
      getHowManyBoatsSeoMetadata(),
      getRouteSeoMetadata(terminal, mate),
      getTerminalLeaderboardSeoMetadata({ id: "7", name: "Seattle" }),
      getVesselLeaderboardSeoMetadata({ id: "1", name: "Tacoma" }),
      getLeaderboardsSeoMetadata(),
    ];

    // validate each source-built schema and its expanded graph
    for (const seo of metadata) {
      expect(isJsonValue(seo.schema)).toBe(true);
      expect(isJsonValue(getSeoSchema(seo, "https://ferry.fyi"))).toBe(true);
    }
  });
});
