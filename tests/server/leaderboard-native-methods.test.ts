import express from "express";
import request from "supertest";
import { describe, expect, it, vi } from "vitest";

import {
  type AutomaticLeaderboardNativeDependencies,
  createAutomaticLeaderboardNativeRouter,
} from "../../server/controllers/api/leaderboardAutomaticNative";

// load the real router without initializing its production persistence services
vi.mock("~/lib/db", () => ({ db: {} }));
vi.mock("~/services/leaderboardAutomaticEnrollment", () => ({}));
vi.mock("~/services/leaderboardAutomaticNativeConfig", () => ({}));
vi.mock("~/services/leaderboardAutomaticCandidateReceipts", () => ({}));
vi.mock("~/services/leaderboardAutomaticTerminalProof", () => ({
  createLeaderboardAutomaticTerminalProofEvaluator: vi.fn(),
}));

const prefix = "/api/leaderboards/native";
const host = "fixture.example.invalid";

// exercise the actual native method table under trusted transport settings
function harness() {
  const ports = {
    authenticate:
      vi.fn<AutomaticLeaderboardNativeDependencies["authenticate"]>(),
    getConfig: vi.fn<AutomaticLeaderboardNativeDependencies["getConfig"]>(),
    getStatus: vi.fn<AutomaticLeaderboardNativeDependencies["getStatus"]>(),
    handleCandidate:
      vi.fn<AutomaticLeaderboardNativeDependencies["handleCandidate"]>(),
    revoke: vi.fn<AutomaticLeaderboardNativeDependencies["revoke"]>(),
  };
  const app = express().set("trust proxy", "loopback");
  app.use(
    prefix,
    createAutomaticLeaderboardNativeRouter({
      ...ports,
      enforceHttps: true,
      enforceOrigin: true,
      trustedOrigin: `https://${host}`,
    })
  );
  const sentinel = vi.fn();
  // distinguish the native terminal from a downstream express 404
  app.use((_req, res) => {
    sentinel();
    res.sendStatus(418);
  });
  return { app, ports, sentinel };
}

// send a well-formed credential so accidental authentication is observable
const nativeHeaders = {
  Authorization: `Bearer ${"A".repeat(43)}`,
  Host: host,
  "X-Forwarded-Proto": "https",
};

describe("isolated native method admission", () => {
  // whitelist exact GET methods without express implicit HEAD dispatch
  it("rejects HEAD for config and status before authentication", async () => {
    const { app, ports, sentinel } = harness();
    // each explicit HEAD rejection must be bodyless
    for (const leaf of ["config", "status"]) {
      const response = await request(app)
        .head(`${prefix}/${leaf}`)
        .set(nativeHeaders)
        .expect(404)
        .expect("Cache-Control", "no-store");
      expect(response.text ?? "").toBe("");
    }
    expect(ports.authenticate).not.toHaveBeenCalled();
    expect(ports.getConfig).not.toHaveBeenCalled();
    expect(ports.getStatus).not.toHaveBeenCalled();
    expect(sentinel).not.toHaveBeenCalled();
  });

  // an unknown native route is never an ordinary API fallback or app request
  it("returns a raw terminal 404 for an unsupported native method or path", async () => {
    const { app, ports, sentinel } = harness();
    const expected = {
      error: "not_found",
      schemaVersion: 1,
      serverPolicyGeneration: null,
    };
    await request(app)
      .get(`${prefix}/unknown`)
      .set(nativeHeaders)
      .expect(404, expected)
      .expect("Cache-Control", "no-store");
    await request(app)
      .post(`${prefix}/status`)
      .set(nativeHeaders)
      .expect(404, expected)
      .expect("Cache-Control", "no-store");
    expect(ports.authenticate).not.toHaveBeenCalled();
    expect(ports.getStatus).not.toHaveBeenCalled();
    expect(sentinel).not.toHaveBeenCalled();
  });
});
