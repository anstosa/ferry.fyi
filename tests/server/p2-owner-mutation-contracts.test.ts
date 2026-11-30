import express from "express";
import request from "supertest";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { adminRouter } from "../../server/controllers/api/admin";
import { clearOwnerAdminVerificationCache } from "../../server/controllers/api/admin/authorization";
import { getAdminConfirmationPhrase } from "../../server/controllers/api/admin/confirmation";
import { createAdReportRouter } from "../../server/controllers/static/adReports";
import type { AdminConfirmationAction } from "../../shared/contracts/admin";

// observe effect arguments without starting a provider or database
const ports = vi.hoisted(() => ({
  ads: {
    campaignReportCsv: vi.fn(),
    createAdReportShare: vi.fn(),
    endAdCampaign: vi.fn(),
    getAdCampaignReport: vi.fn(),
    getSharedAdCampaignReport: vi.fn(),
    listAdCampaigns: vi.fn(),
    listAdReportShares: vi.fn(),
    revokeAdReportShare: vi.fn(),
  },
  content: {
    getAdminContent: vi.fn(),
    saveAnnouncement: vi.fn(),
    setCrawlerPolicy: vi.fn(),
    setLeaderboardDiscovery: vi.fn(),
    setMaintenance: vi.fn(),
  },
  features: { getFeatureFlagState: vi.fn() },
  moderation: {
    getLeaderboardSubjectState: vi.fn(),
    resetLeaderboardProfile: vi.fn(),
    setLeaderboardProfileHidden: vi.fn(),
  },
  notifications: {
    previewAdminNotification: vi.fn(),
    sendAdminNotification: vi.fn(),
  },
  operations: { isAdminOperationName: vi.fn(), runAdminOperation: vi.fn() },
}));

// preserve real routing and confirmation with isolated application seams
vi.mock("~/lib/admin/adCampaigns", () => ports.ads);
vi.mock("~/lib/admin/content", () => ports.content);
vi.mock("~/lib/admin/leaderboardModeration", () => ports.moderation);
vi.mock("~/lib/admin/notificationSend", () => ports.notifications);
vi.mock("~/lib/admin/operations", () => ports.operations);
vi.mock("~/lib/leaderboardFlags", () => ports.features);
vi.mock("~/lib/auth0Admin", () => ({
  // resolve only the supplied synthetic owner claims
  getAuth0UserInfo: () =>
    Promise.resolve({ email: "anstosa@gmail.com", subject: "auth0|owner" }),
}));

const admin = "/api/admin";
const owner = "auth0|owner";
const subject = "auth0|fixture-rider";
const id = "00000000-0000-4000-8000-000000000001";
const share = "00000000-0000-4000-8000-000000000002";
const other = "00000000-0000-4000-8000-000000000003";
const notices = { title: " Fixture notice ", body: " Fixture body " };
const report = { totals: { clicks: "2" } };
const csv = "kind,count\nclick,2\n";

// mount the real owner composition root with already-validated fixture claims
function appFor() {
  const app = express();
  app.use("/ad-reports", createAdReportRouter());
  app.use(express.json());
  app.use((req, _res, next) => {
    req.auth = {
      payload: { sub: owner },
      header: { alg: "RS256" },
      token: "fixture-identity",
    };
    next();
  });
  app.use(admin, adminRouter);
  return request(app);
}

// use the production phrase builder for an exact action and target
function confirm(action: AdminConfirmationAction, target: string) {
  return {
    action,
    target,
    confirmation: getAdminConfirmationPhrase(action, target),
  };
}

// prove confirmation is checked before dispatch and the verified phrase is not forwarded
async function expectMutation({
  action,
  target,
  wrongTarget,
  call,
  effect,
  input = {},
  result,
  status = 200,
}: {
  action: AdminConfirmationAction;
  target: string;
  wrongTarget: string;
  call: () => request.Test;
  effect: ReturnType<typeof vi.fn>;
  input?: Record<string, unknown>;
  result: object;
  status?: number;
}) {
  effect.mockClear();
  await call()
    .send({ ...input, ...confirm(action, wrongTarget) })
    .expect(400, { error: "Invalid typed confirmation" });
  expect(effect).not.toHaveBeenCalled();
  effect.mockResolvedValueOnce(result);
  await call()
    .send({ ...input, ...confirm(action, target) })
    .expect(status, result)
    .expect("Cache-Control", "no-store");
  expect(effect).toHaveBeenCalledOnce();
  expect(JSON.stringify(effect.mock.calls)).not.toContain("CONFIRM ");
}

describe("owner mutation contracts", () => {
  // isolate effects and owner verification between tests
  beforeEach(() => {
    clearOwnerAdminVerificationCache();
    vi.resetAllMocks();
  });

  // keep owner reads bound to the selected campaign and output format
  it("lists campaigns and share summaries and preserves CSV attachment routing", async () => {
    const app = appFor();
    const placementKey = "schedule--3--7";
    const campaignList = { campaigns: [{ id }] };
    const shares = { shares: [{ id: share }] };
    ports.ads.listAdCampaigns.mockResolvedValue(campaignList);
    ports.ads.listAdReportShares.mockResolvedValue(shares);
    ports.ads.getAdCampaignReport.mockResolvedValue(report);
    ports.ads.campaignReportCsv.mockReturnValue(csv);

    await app
      .get(`${admin}/ads/campaigns`)
      .query({ placementKey })
      .expect(200, campaignList);
    expect(ports.ads.listAdCampaigns).toHaveBeenCalledExactlyOnceWith(
      placementKey
    );
    await app.get(`${admin}/ads/campaigns/${id}/shares`).expect(200, shares);
    expect(ports.ads.listAdReportShares).toHaveBeenCalledExactlyOnceWith(id);
    await app.get(`${admin}/ads/reports/campaigns/${id}`).expect(200, report);
    await app
      .get(`${admin}/ads/reports/campaigns/${id}.csv`)
      .expect(200, csv)
      .expect("Content-Type", /text\/csv/)
      .expect(
        "Content-Disposition",
        `attachment; filename=ad-campaign-${id}.csv`
      );
    expect(ports.ads.getAdCampaignReport.mock.calls).toEqual([[id], [id]]);
    expect(ports.ads.campaignReportCsv).toHaveBeenCalledExactlyOnceWith(report);
  });

  // bind each destructive or token-issuing action to its path resource
  it("binds campaign ending, share creation, and share revocation to separate targets", async () => {
    const app = appFor();
    await expectMutation({
      action: "end-ad-campaign",
      target: `ad-campaign:${id}:end`,
      wrongTarget: `ad-campaign:${other}:end`,
      call: () => app.post(`${admin}/ads/campaigns/${id}/end`),
      effect: ports.ads.endAdCampaign,
      result: { ended: true, id },
    });
    expect(ports.ads.endAdCampaign).toHaveBeenCalledExactlyOnceWith(id);
    await expectMutation({
      action: "create-ad-report-share",
      target: `ad-campaign:${id}:share`,
      wrongTarget: `ad-campaign:${other}:share`,
      call: () => app.post(`${admin}/ads/campaigns/${id}/shares`),
      effect: ports.ads.createAdReportShare,
      result: { id: share },
      status: 201,
    });
    expect(ports.ads.createAdReportShare).toHaveBeenCalledExactlyOnceWith(id);
    await expectMutation({
      action: "revoke-ad-report-share",
      target: `ad-report-share:${share}`,
      wrongTarget: `ad-report-share:${other}`,
      call: () => app.post(`${admin}/ads/shares/${share}/revoke`),
      effect: ports.ads.revokeAdReportShare,
      result: { revoked: true },
    });
    expect(ports.ads.revokeAdReportShare).toHaveBeenCalledExactlyOnceWith(
      share
    );
  });

  // verify the private export handler rather than the browser download mock
  it("exports only a valid body-token report as a no-store CSV attachment", async () => {
    const app = appFor();
    ports.ads.getSharedAdCampaignReport
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce(report);
    ports.ads.campaignReportCsv.mockReturnValue(csv);
    await app
      .post("/ad-reports/report-export")
      .send({ token: "invalid-fixture" })
      .expect(404, "Not found")
      .expect("Cache-Control", "no-store");
    expect(ports.ads.campaignReportCsv).not.toHaveBeenCalled();
    await app
      .post("/ad-reports/report-export")
      .send({ token: "fixture-report" })
      .expect(200, csv)
      .expect("Cache-Control", "no-store")
      .expect(
        "Content-Disposition",
        "attachment; filename=ferry-fyi-campaign-report.csv"
      );
    expect(ports.ads.getSharedAdCampaignReport.mock.calls).toEqual([
      ["invalid-fixture"],
      ["fixture-report"],
    ]);
    expect(ports.ads.campaignReportCsv).toHaveBeenCalledExactlyOnceWith(report);
  });

  // keep previews inert and bind each send to its own authenticated scope
  it("separates targeted and owner test previews from confirmed sends", async () => {
    const app = appFor();
    const targeted = `/targeted/${encodeURIComponent(subject)}`;
    ports.notifications.previewAdminNotification.mockResolvedValue({
      recipientCount: 1,
    });
    await app
      .post(`${admin}/notifications${targeted}/preview`)
      .send(notices)
      .expect(200, { recipientCount: 1 });
    await app
      .post(`${admin}/notifications/test/preview`)
      .send({ ...notices, subject })
      .expect(200, { recipientCount: 1 });
    expect(ports.notifications.previewAdminNotification.mock.calls).toEqual([
      [{ mode: "targeted", subject }],
      [{ mode: "test", subject: owner }],
    ]);
    expect(ports.notifications.sendAdminNotification).not.toHaveBeenCalled();

    const result = { acceptedCount: 1, delivery: "not-confirmed" };
    await expectMutation({
      action: "send-targeted-notification",
      target: `notification:targeted:${subject}`,
      wrongTarget: `notification:targeted:${owner}`,
      call: () => app.post(`${admin}/notifications${targeted}/send`),
      input: notices,
      effect: ports.notifications.sendAdminNotification,
      result,
    });
    expect(
      ports.notifications.sendAdminNotification
    ).toHaveBeenCalledExactlyOnceWith({
      mode: "targeted",
      subject,
      title: "Fixture notice",
      body: "Fixture body",
    });
    await expectMutation({
      action: "send-test-notification",
      target: `notification:test:${owner}`,
      wrongTarget: `notification:test:${subject}`,
      call: () => app.post(`${admin}/notifications/test/send`),
      input: { ...notices, subject },
      effect: ports.notifications.sendAdminNotification,
      result,
    });
    expect(
      ports.notifications.sendAdminNotification
    ).toHaveBeenCalledExactlyOnceWith({
      mode: "test",
      subject: owner,
      title: "Fixture notice",
      body: "Fixture body",
    });
  });

  // preserve pagination, decoded subject identity and distinct moderation actions
  it("bounds subject lookup and requires the exact hide, opt-out, or reset action", async () => {
    const app = appFor();
    const base = `${admin}/leaderboards/subjects/${encodeURIComponent(subject)}`;
    ports.moderation.getLeaderboardSubjectState.mockResolvedValue({ subject });
    await app.get(base).query({ limit: 101 }).expect(400);
    expect(ports.moderation.getLeaderboardSubjectState).not.toHaveBeenCalled();
    await app.get(base).query({ limit: 3, offset: 2 }).expect(200, { subject });
    expect(
      ports.moderation.getLeaderboardSubjectState
    ).toHaveBeenCalledExactlyOnceWith(subject, { limit: 3, offset: 2 });

    const target = `user:${subject}`;
    const wrongTarget = `user:${owner}`;
    const hide = ports.moderation.setLeaderboardProfileHidden;
    await app
      .post(`${base}/opt-out`)
      .send(confirm("hide-leaderboard-profile", target))
      .expect(400);
    expect(hide).not.toHaveBeenCalled();
    await expectMutation({
      action: "hide-leaderboard-profile",
      target,
      wrongTarget,
      call: () => app.post(`${base}/hide`),
      effect: hide,
      result: { hidden: true, subject },
    });
    expect(hide).toHaveBeenCalledExactlyOnceWith(subject, true);
    await expectMutation({
      action: "opt-out-user",
      target,
      wrongTarget,
      call: () => app.post(`${base}/opt-out`),
      effect: hide,
      result: { hidden: true, subject },
    });
    expect(hide).toHaveBeenCalledExactlyOnceWith(subject, true);
    await expectMutation({
      action: "reset-leaderboard-profile",
      target,
      wrongTarget,
      call: () => app.post(`${base}/reset`),
      effect: ports.moderation.resetLeaderboardProfile,
      result: { deletedCheckins: 3 },
    });
    expect(
      ports.moderation.resetLeaderboardProfile
    ).toHaveBeenCalledExactlyOnceWith(subject);
  });

  // allow only the fixed rebuild operation and preserve already-running status
  it("confirms the fixed leaderboard rebuild and reports a busy operation without retrying", async () => {
    const app = appFor();
    const result = { started: false, operation: { status: "running" } };
    ports.operations.isAdminOperationName.mockReturnValue(true);
    await expectMutation({
      action: "run-operation",
      target: "operation:leaderboard-rebuild",
      wrongTarget: "operation:wsf-refresh",
      call: () => app.post(`${admin}/leaderboards/rebuild`),
      effect: ports.operations.runAdminOperation,
      result,
      status: 409,
    });
    expect(
      ports.operations.isAdminOperationName
    ).toHaveBeenCalledExactlyOnceWith("leaderboard-rebuild");
    expect(ports.operations.runAdminOperation).toHaveBeenCalledExactlyOnceWith(
      "leaderboard-rebuild"
    );
  });

  // retain the exact content read and route-derived announcement identity
  it("reads owner content and binds announcement edits to the path ID", async () => {
    const app = appFor();
    const content = { announcements: [{ id, title: "Fixture" }] };
    ports.content.getAdminContent.mockResolvedValue(content);
    await app
      .get(`${admin}/content`)
      .expect(200, content)
      .expect("Cache-Control", "no-store");
    await expectMutation({
      action: "publish-announcement",
      target: `announcement:${id}`,
      wrongTarget: `announcement:${other}`,
      call: () => app.put(`${admin}/content/announcements/${id}`),
      effect: ports.content.saveAnnouncement,
      input: { title: "Fixture" },
      result: { id, title: "Fixture" },
    });
    expect(ports.content.saveAnnouncement).toHaveBeenCalledExactlyOnceWith(
      id,
      expect.objectContaining({ title: "Fixture" })
    );
  });

  // similarly shaped site controls must not share an authorization target
  it("binds maintenance, crawler policy, and leaderboard discovery to distinct controls", async () => {
    const app = appFor();
    const base = `${admin}/content`;
    await expectMutation({
      action: "set-maintenance-banner",
      target: "site:maintenance",
      wrongTarget: "site:settings",
      call: () => app.put(`${base}/maintenance`),
      effect: ports.content.setMaintenance,
      input: { enabled: true, message: "Fixture" },
      result: { enabled: true },
    });
    expect(ports.content.setMaintenance).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ enabled: true, message: "Fixture" })
    );
    await expectMutation({
      action: "update-crawler-policy",
      target: "site:crawler-policy",
      wrongTarget: "site:leaderboard-discovery",
      call: () => app.put(`${base}/crawler-policy`),
      effect: ports.content.setCrawlerPolicy,
      input: { aiCrawlers: "disallow" },
      result: { aiCrawlers: "disallow" },
    });
    expect(ports.content.setCrawlerPolicy).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ aiCrawlers: "disallow" })
    );
    await expectMutation({
      action: "update-crawler-policy",
      target: "site:leaderboard-discovery",
      wrongTarget: "site:crawler-policy",
      call: () => app.put(`${base}/leaderboard-discovery`),
      effect: ports.content.setLeaderboardDiscovery,
      input: { leaderboardIndexingEnabled: false },
      result: { leaderboardIndexingEnabled: false },
    });
    expect(
      ports.content.setLeaderboardDiscovery
    ).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ leaderboardIndexingEnabled: false })
    );
  });

  // keep the scoped owner feature reads separate from the legacy aggregate route
  it("reads only the exact parent or child feature state requested", async () => {
    const app = appFor();
    const parent = { name: "leaderboards", enabled: true };
    const child = { name: "automaticLeaderboardCheckins", enabled: false };
    ports.features.getFeatureFlagState
      .mockResolvedValueOnce(parent)
      .mockResolvedValueOnce(child);
    await app.get(`${admin}/features/leaderboards`).expect(200, parent);
    await app
      .get(`${admin}/features/automaticLeaderboardCheckins`)
      .expect(200, child);
    expect(ports.features.getFeatureFlagState.mock.calls).toEqual([
      [parent.name],
      [child.name],
    ]);
  });
});
