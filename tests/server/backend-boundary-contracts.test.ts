import express from "express";
import request from "supertest";
import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  sanitizeUserUpdate,
  userRouter,
} from "../../server/controllers/api/user";

// expose the isolated deletion effect
const accountDeletion = vi.hoisted(() => ({
  deleteFerryUserAccount: vi.fn(),
}));

// isolate persistence imports from the boundary harness
vi.mock("~/models/UserSettings", () => ({
  UserSettings: { findOrCreate: vi.fn() },
}));
// isolate ticket cleanup imports from the boundary harness
vi.mock("~/lib/wsf/userTicketCache", () => ({
  deleteUnsavedUserTickets: vi.fn(),
}));
vi.mock("~/lib/accountDeletion", () => accountDeletion);
// isolate supporter imports from the boundary harness
vi.mock("~/lib/supporter", () => ({
  getSupporterSummaryForSubject: vi.fn(),
}));

// create the narrow authenticated boundary harness
const createApp = (): express.Express => {
  const app = express();
  app.use(express.json());
  // inject the authenticated subject
  app.use((request_, response, next) => {
    response.locals.user = { sub: "auth0|person" };
    next();
  });
  app.use("/api/user", userRouter);
  return app;
};

describe("backend account boundary contracts", () => {
  // reset the isolated deletion effect
  beforeEach(() => {
    accountDeletion.deleteFerryUserAccount
      .mockReset()
      .mockResolvedValue({ status: "complete" });
  });

  // preserve the existing raw-input allow-list behavior
  it("sanitizes only consumed update fields and ignores extra or invalid input", () => {
    expect(
      sanitizeUserUpdate({
        app_metadata: { fcmToken: "token", ignored: "value" },
        favoriteRouteIds: "not-an-array",
        ignored: { nested: true },
      })
    ).toEqual({ app_metadata: { fcmToken: "token" } });
  });

  // distinguish ignored request extras from the exact response contract
  it("ignores deletion input extras while returning only the exact status", async () => {
    const response = await request(createApp())
      .delete("/api/user")
      .send({
        confirmation: "DELETE",
        continuingBillingAcknowledged: "not-true",
        ignored: { nested: true },
      })
      .expect(200);

    expect(response.body).toEqual({ status: "complete" });
    expect(accountDeletion.deleteFerryUserAccount).toHaveBeenCalledWith(
      "auth0|person",
      false
    );
  });
});
