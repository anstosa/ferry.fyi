// @vitest-environment jsdom
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const push = vi.hoisted(() => ({
  state: { status: "prompt", accountReady: false },
  request: vi.fn()
}));

vi.mock("~/lib/push", () => ({
  enableDeviceNotifications: push.request,
  useNotificationReadiness: () => push.state
}));
vi.mock("~/static/images/icons/solid/bell-slash.svg", () => ({
  default: () => null
}));

import { NotificationPermissionWarning } from "../../client/components/NotificationPermissionWarning";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;

describe("NotificationPermissionWarning", () => {
  let root: Root | undefined;
  let container: HTMLDivElement;

  // reset independent permission and provider readiness
  beforeEach(() => {
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    push.state = { status: "prompt", accountReady: false };
    push.request.mockReset().mockResolvedValue(true);
  });

  // remove the mounted warning between cases
  afterEach(() => {
    act(() => root?.unmount());
    root = undefined;
    document.body.innerHTML = "";
  });

  const renderWarning = async (): Promise<void> => {
    await act(async () => {
      root?.render(
        React.createElement(NotificationPermissionWarning, { hasAlerts: true })
      );
    });
  };

  it("requests authorization from its button and retains pending setup feedback", async () => {
    await renderWarning();
    const button = container.querySelector("button");
    expect(button?.textContent).toBe("Allow notifications");
    expect(push.request).not.toHaveBeenCalled();
    await act(async () => button?.click());
    expect(push.request).toHaveBeenCalledOnce();
    push.state = { status: "pending", accountReady: false };
    await renderWarning();
    expect(container.textContent).toContain("Your alerts are saved.");
    expect(container.textContent).toContain("setup notification");
    push.state = { status: "ready", accountReady: true };
    await renderWarning();
    expect(container.textContent).toBe("");
  });

  it("explains blocked and unsupported installations without offering another permission prompt", async () => {
    push.state = { status: "denied", accountReady: false };
    await renderWarning();
    expect(container.textContent).toContain("app or browser settings");
    expect(container.querySelector("button")).toBeNull();
    push.state = { status: "unsupported", accountReady: false };
    await renderWarning();
    expect(container.textContent).toContain("Home Screen");
    expect(container.querySelector("button")).toBeNull();
    expect(push.request).not.toHaveBeenCalled();
  });
});
