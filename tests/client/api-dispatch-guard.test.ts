import { expect, it, vi } from "vitest";

import { post } from "../../client/lib/api";

const transport = vi.hoisted(() => ({
  // hold module resolution at the adapter's asynchronous handoff
  loading: Promise.withResolvers<void>(),
  ready: Promise.withResolvers<void>(),
  isNativePlatform: vi.fn().mockReturnValue(true),
  request: vi.fn().mockResolvedValue({
    data: { body: { status: "sent" } },
    status: 200,
  }),
}));

// keep the real api adapter while controlling when the bridge becomes available
vi.mock("@capacitor/core", async () => {
  transport.loading.resolve();
  await transport.ready.promise;
  return { Capacitor: transport, CapacitorHttp: transport };
});

// a session switch while loading the bridge must prevent dispatch
it("checks the initiating account at the transport boundary", async () => {
  const path = "/user/email-verification";
  const firstAccount = {};
  const secondAccount = {};
  let owner = firstAccount;
  const stale = post(path, {}, "old-token", () => owner === firstAccount);
  await transport.loading.promise;
  owner = secondAccount;
  transport.ready.resolve();
  await expect(stale).rejects.toThrow("The active account changed");
  expect(transport.request).not.toHaveBeenCalled();

  // a current account can reach the same bridge on native and web
  vi.stubEnv("BASE_URL", "https://fixture.example.test");
  try {
    for (const native of [true, false]) {
      transport.isNativePlatform.mockReturnValue(native);
      await expect(
        post(path, {}, "current-token", () => owner === secondAccount)
      ).resolves.toEqual({ status: "sent" });
      expect(transport.request).toHaveBeenLastCalledWith({
        method: "POST",
        url: `${native ? "https://fixture.example.test" : ""}/api${path}`,
        headers: {
          "Content-Type": "application/json",
          Authorization: "Bearer current-token",
        },
        data: {},
      });
    }
  } finally {
    vi.unstubAllEnvs();
  }
});
