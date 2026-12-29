import { beforeEach, describe, expect, it, vi } from "vitest";

const mock = vi.hoisted(() => ({
  sendPush: vi.fn(),
  readyAccountPushes: vi.fn()
}));
vi.mock("~/lib/push", () => ({ sendPush: mock.sendPush }));
vi.mock("~/services/notifications/recipients", () => ({
  readyAccountPushes: mock.readyAccountPushes
}));

import {
  previewAdminNotification,
  sendAdminNotification
} from "../../../server/lib/admin/notificationSend";

describe("admin notification sends", () => {
  // provide two synthetic verified destinations without resolving live targets
  beforeEach(() => {
    vi.clearAllMocks();
    vi.stubEnv("BASE_URL", "https://ferry.fyi");
    mock.readyAccountPushes.mockImplementation(({ data }) => [
      { data, kind: "account", installationId: "verified-first" },
      { data, kind: "account", installationId: "verified-second" }
    ]);
    mock.sendPush.mockResolvedValue({ providerSubmission: "accepted" });
  });

  // share the device resolver between preview and provider submissions
  it("counts all verified devices and represents uncertain acceptance separately", async () => {
    await expect(
      previewAdminNotification({ mode: "test", subject: "auth0|owner" })
    ).resolves.toEqual({ recipientCount: 2 });
    mock.sendPush.mockResolvedValueOnce({
      providerSubmission: "unknown",
      reason: "unavailable"
    });
    await expect(
      sendAdminNotification({
        body: "This is a push test.",
        mode: "test",
        subject: "auth0|owner",
        title: "Ferry FYI test"
      })
    ).resolves.toEqual({
      acceptedCount: 1,
      delivery: "not-confirmed",
      notSubmittedCount: 0,
      recipientCount: 2,
      unknownCount: 1
    });
    expect(mock.sendPush).toHaveBeenCalledWith({
      kind: "account",
      installationId: "verified-first",
      data: {
        body: "This is a push test.",
        title: "Ferry FYI test",
        type: "admin-notice",
        url: "https://ferry.fyi"
      }
    });
    expect(mock.readyAccountPushes).toHaveBeenCalledWith(
      expect.objectContaining({ subject: "auth0|owner" })
    );
  });

  // missing targeted input never switches to all devices
  it("requires an explicit target for targeted and test modes", async () => {
    await expect(
      previewAdminNotification({ mode: "targeted" })
    ).resolves.toEqual({ recipientCount: 0 });
    expect(mock.readyAccountPushes).not.toHaveBeenCalled();
  });
});
