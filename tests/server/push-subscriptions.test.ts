import { DateTime } from "luxon";
import { beforeEach, describe, expect, it, vi } from "vitest";

const fixtures = vi.hoisted(() => ({
  findAll: vi.fn(),
  findByPk: vi.fn(),
  devices: vi.fn()
}));

vi.mock("~/models/UserSettings", () => ({ UserSettings: fixtures }));
vi.mock("~/models/Notifications", () => ({
  NotificationInstallation: { findAll: fixtures.devices },
  NotificationFollowRuleRevision: {
    findOne: vi.fn().mockResolvedValue({ id: "revision" })
  }
}));
vi.mock("~/lib/db", () => ({
  db: { transaction: (action: () => unknown) => action() }
}));
vi.mock("~/lib/admin/sessionRevocation", () => ({
  lockSubjectAuthorization: vi.fn()
}));

import { getSubscribedTerminalPushMessages } from "~/lib/pushSubscriptions";
import { createPushMessage } from "../../server/lib/pushMessage";

// create a fixture with independently persisted device records
const makeSettings = (
  subject: string,
  appMetadata: Record<string, unknown>
) => {
  const settings = { subject, appMetadata };
  fixtures.findByPk.mockResolvedValue(settings);
  return settings;
};

// collect only the bounded fixture destinations
const messagesFor = async (
  input: Parameters<typeof getSubscribedTerminalPushMessages>[0]
) => Array.fromAsync(getSubscribedTerminalPushMessages(input));

describe("push subscriptions", () => {
  beforeEach(() => {
    vi.stubEnv("FIREBASE_PROJECT_ID", "notification-fixture");
    fixtures.findAll.mockReset();
    fixtures.devices
      .mockReset()
      .mockImplementation(async ({ where }) => [
        {
          id: `${where.subject}-verified-device`,
          bindingRevision: 2,
          tokenRevision: 1
        }
      ]);
  });

  it("matches route subscriptions by channel", async () => {
    fixtures.findAll.mockResolvedValueOnce([
      makeSettings("delay-user", {
        alertSubscriptions: { "5:14": ["delays"] },
        fcmToken: "delay-token",
      }),
      makeSettings("cancel-user", {
        alertSubscriptions: { "5:14": ["cancellations"] },
        fcmToken: "cancel-token",
      }),
    ]);

    const messages = await messagesFor({
      channel: "delays",
      data: { title: "Delay" },
      terminalIds: ["14", "5"],
    });

    expect(messages).toMatchObject([
      {
        data: { title: "Delay" },
        installationId: "delay-user-verified-device",
        subject: "delay-user"
      }
    ]);
  });

  it("adds display and deep-link fields to complete alert messages", async () => {
    fixtures.findAll.mockResolvedValueOnce([
      makeSettings("delay-user", {
        alertSubscriptions: { "5:14": ["delays"] },
        fcmToken: "delay-token",
      }),
    ]);

    const messages = await messagesFor({
      channel: "delays",
      data: {
        body: "Tokitae is delayed",
        title: "Mukilteo/Clinton delay",
        url: "https://ferry.fyi/mukilteo/clinton",
      },
      terminalIds: ["14", "5"],
    });

    expect(
      createPushMessage(
        messages[0].data,
        "verified-target",
        15,
        new Date(15_000)
      )
    ).toEqual({
      android: { priority: "high", ttl: "15s" },
      apns: { headers: { "apns-expiration": "15" } },
      data: {
        body: "Tokitae is delayed",
        title: "Mukilteo/Clinton delay",
        url: "https://ferry.fyi/mukilteo/clinton"
      },
      notification: {
        body: "Tokitae is delayed",
        title: "Mukilteo/Clinton delay"
      },
      token: "verified-target",
      webpush: {
        headers: { TTL: "15" },
        fcm_options: { link: "https://ferry.fyi/mukilteo/clinton" }
      }
    });
  });

  it("matches scheduled alert rules by direction, day, time, and channel", async () => {
    fixtures.findAll.mockResolvedValueOnce([
      makeSettings("commuter", {
        alertRules: [
          {
            channels: ["delays"],
            daysOfWeek: [1, 2, 3, 4, 5],
            endTime: "07:30",
            id: "morning",
            routeKey: "14:5",
            startTime: "06:00",
            terminalIds: ["14"],
          },
        ],
        fcmToken: "commuter-token",
      }),
      makeSettings("wrong-direction", {
        alertRules: [
          {
            channels: ["delays"],
            daysOfWeek: [1, 2, 3, 4, 5],
            endTime: "07:30",
            id: "reverse",
            routeKey: "14:5",
            startTime: "06:00",
            terminalIds: ["5"],
          },
        ],
        fcmToken: "reverse-token",
      }),
    ]);

    const messages = await messagesFor({
      channel: "delays",
      data: { title: "Delay" },
      departureTerminalId: "14",
      departureTimes: [DateTime.fromISO("2026-07-06T06:45:00").toSeconds()],
      terminalIds: ["14", "5"],
    });

    expect(messages).toMatchObject([
      {
        data: { title: "Delay" },
        installationId: "commuter-verified-device",
        subject: "commuter"
      }
    ]);
  });

  it("matches sailing update messages only for one-time sailing rules", async () => {
    fixtures.findAll.mockResolvedValueOnce([
      makeSettings("single-sailing", {
        alertRules: [
          {
            channels: ["sailing-updates"],
            date: "2026-07-06",
            daysOfWeek: [1],
            endTime: "06:45",
            id: "single",
            routeKey: "14:5",
            startTime: "06:45",
            terminalIds: ["14"],
          },
        ],
        fcmToken: "single-token",
      }),
      makeSettings("recurring-route", {
        alertRules: [
          {
            channels: ["sailing-updates"],
            daysOfWeek: [1, 2, 3, 4, 5],
            endTime: "24:00",
            id: "recurring",
            routeKey: "14:5",
            startTime: "00:00",
            terminalIds: ["14"],
          },
        ],
        fcmToken: "recurring-token",
      }),
    ]);

    fixtures.findByPk.mockResolvedValueOnce({
      appMetadata: {
        alertRules: [
          {
            channels: ["sailing-updates"],
            date: "2026-07-06",
            daysOfWeek: [1],
            endTime: "06:45",
            startTime: "06:45",
            id: "single",
            routeKey: "14:5",
            terminalIds: ["14"]
          }
        ]
      }
    });
    const messages = await messagesFor({
      channel: "sailing-updates",
      data: { title: "Boarding" },
      departureTerminalId: "14",
      departureTimes: [DateTime.fromISO("2026-07-06T06:45:00").toSeconds()],
      oneTimeOnly: true,
      terminalIds: ["14", "5"],
    });

    expect(messages).toMatchObject([
      {
        data: { title: "Boarding" },
        installationId: "single-sailing-verified-device",
        subject: "single-sailing"
      }
    ]);
  });

  it("matches a one-sailing alert rule when start and end are the same", async () => {
    fixtures.findAll.mockResolvedValueOnce([
      makeSettings("single-sailing", {
        alertRules: [
          {
            channels: ["delays"],
            daysOfWeek: [1, 2, 3, 4, 5],
            endTime: "06:45",
            id: "single",
            routeKey: "14:5",
            startTime: "06:45",
            terminalIds: ["14"],
          },
        ],
        fcmToken: "single-token",
      }),
    ]);

    const messages = await messagesFor({
      channel: "delays",
      data: { title: "Delay" },
      departureTerminalId: "14",
      departureTimes: [DateTime.fromISO("2026-07-06T06:45:00").toSeconds()],
      terminalIds: ["14", "5"],
    });

    expect(messages).toMatchObject([
      {
        data: { title: "Delay" },
        installationId: "single-sailing-verified-device",
        subject: "single-sailing"
      }
    ]);
  });

  // one-time sailing date
  it("matches dated one-time sailing rules only on the selected day", async () => {
    const settings = [
      makeSettings("single-day-sailing", {
        alertRules: [
          {
            channels: ["delays"],
            date: "2026-07-06",
            daysOfWeek: [1],
            endTime: "06:45",
            id: "single-day",
            routeKey: "14:5",
            startTime: "06:45",
            terminalIds: ["14"],
          },
        ],
        fcmToken: "single-day-token",
      }),
    ];
    fixtures.findAll.mockResolvedValueOnce(settings);

    const selectedDayMessages = await messagesFor({
      channel: "delays",
      data: { title: "Delay" },
      departureTerminalId: "14",
      departureTimes: [DateTime.fromISO("2026-07-06T06:45:00").toSeconds()],
      terminalIds: ["14", "5"],
    });

    fixtures.findAll.mockResolvedValueOnce(settings);

    const nextWeekMessages = await messagesFor({
      channel: "delays",
      data: { title: "Delay" },
      departureTerminalId: "14",
      departureTimes: [DateTime.fromISO("2026-07-13T06:45:00").toSeconds()],
      terminalIds: ["14", "5"],
    });

    expect(selectedDayMessages).toMatchObject([
      {
        data: { title: "Delay" },
        installationId: "single-day-sailing-verified-device",
        subject: "single-day-sailing"
      }
    ]);
    expect(nextWeekMessages).toEqual([]);
  });

  // legacy scalar targets must never enter the ready device fanout
  it("ignores a subscribed account without verified devices", async () => {
    fixtures.findAll.mockResolvedValueOnce([
      makeSettings("legacy", {
        alertSubscriptions: { "5:14": ["delays"] },
        fcmToken: "legacy-token"
      })
    ]);
    fixtures.devices.mockResolvedValueOnce([]);
    await expect(
      messagesFor({
        channel: "delays",
        data: { title: "Delay" },
        terminalIds: ["14", "5"]
      })
    ).resolves.toEqual([]);
  });

  it("uses the current time for terminal alerts without a sailing", async () => {
    fixtures.findAll.mockResolvedValueOnce([
      makeSettings("service-user", {
        alertRules: [
          {
            channels: ["service-alerts"],
            daysOfWeek: [1, 2, 3, 4, 5],
            endTime: "17:00",
            id: "afternoon",
            routeKey: "14:5",
            startTime: "15:30",
            terminalIds: ["5"],
          },
        ],
        fcmToken: "service-token",
      }),
    ]);

    const messages = await messagesFor({
      channel: "service-alerts",
      currentTime: DateTime.fromISO("2026-07-06T16:00:00"),
      data: { title: "Service" },
      terminalIds: ["5"],
    });

    expect(messages).toMatchObject([
      {
        data: { title: "Service" },
        installationId: "service-user-verified-device",
        subject: "service-user"
      }
    ]);
  });

  it("converts old multi-stop terminal alerts into pair matches", async () => {
    fixtures.findAll.mockResolvedValueOnce([
      makeSettings("old-anacortes-user", {
        fcmToken: "old-anacortes-token",
        subscribedTerminals: ["1"],
      }),
    ]);

    const messages = await messagesFor({
      channel: "delays",
      data: { title: "Delay" },
      departureTerminalId: "1",
      terminalIds: ["1", "13"],
    });

    expect(messages).toMatchObject([
      {
        data: { title: "Delay" },
        installationId: "old-anacortes-user-verified-device",
        subject: "old-anacortes-user"
      }
    ]);
  });

  it("converts old terminal alerts before matching channels", async () => {
    fixtures.findAll.mockResolvedValueOnce([
      makeSettings("old-terminal-user", {
        fcmToken: "old-terminal-token",
        subscribedTerminals: ["14"],
      }),
    ]);

    const messages = await messagesFor({
      channel: "cancellations",
      data: { title: "Cancellation" },
      terminalIds: ["14", "5"],
    });

    expect(messages).toMatchObject([
      {
        data: { title: "Cancellation" },
        installationId: "old-terminal-user-verified-device",
        subject: "old-terminal-user"
      }
    ]);
  });
});
