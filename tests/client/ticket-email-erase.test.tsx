// @vitest-environment jsdom

import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

import { TicketEmailDevErase } from "../../client/components/TicketEmailDevErase";
import {
  installTicketEmailErase,
  stripTicketEmailCapability,
} from "../../client/lib/ticketEmailErase";
import { TicketEmailResume } from "../../client/components/TicketEmailResume";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;
let root: Root | undefined;
let cleanupErase: (() => void) | undefined;

// keep each erasure capability isolated
afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  cleanupErase?.();
  cleanupErase = undefined;
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/tickets");
});

// run the real pre-auth bootstrap lane against a synthetic location
const render = (): HTMLElement => {
  const entry = installTicketEmailErase(window);
  cleanupErase = entry.cleanup;
  expect(entry.isolated).toBe(true);
  return document.body;
};

// make deletion an explicit user action
describe("retained email ticket erasure", () => {
  // email scanners must not trigger an erasure
  it("scrubs the capability but does not submit on page load", async () => {
    const token = "a".repeat(64);
    window.history.replaceState(
      null,
      "",
      `/tickets#erase-email-tickets=${token}`
    );
    const fetcher = vi.fn().mockResolvedValue({ status: 204 });
    vi.stubGlobal("fetch", fetcher);
    const container = render();
    expect(window.location.hash).toBe("");
    expect(window.location.pathname).toBe("/ticket-email-erase");
    expect(fetcher).not.toHaveBeenCalled();
    expect(container.textContent).toContain(
      "Opening this page does not delete"
    );
    const button = container.querySelector("button");
    expect(button).not.toBeNull();
    // require a deliberate click before redemption
    await act(async () => {
      button?.click();
      await Promise.resolve();
    });
    expect(fetcher).toHaveBeenCalledWith(
      "/api/integrations/ticket-email/erase",
      expect.objectContaining({
        method: "POST",
        credentials: "omit",
        redirect: "error",
        referrerPolicy: "no-referrer",
        body: `token=${token}`,
      })
    );
    expect(container.querySelector('[role="status"]')?.textContent).toContain(
      "If this link was valid and unexpired"
    );
    expect(container.querySelector("button")).toBeNull();
  });

  // never convert arbitrary fragments into a request
  it("ignores malformed and unrelated fragments", async () => {
    window.history.replaceState(
      null,
      "",
      "/tickets#erase-email-tickets=invalid"
    );
    const fetcher = vi.fn();
    vi.stubGlobal("fetch", fetcher);
    const container = render();
    expect(container.textContent).toContain("missing or invalid");
    expect(container.querySelector("button")).toBeNull();
    expect(window.location.hash).toBe("");
    expect(fetcher).not.toHaveBeenCalled();
  });
  // remove capabilities before app listeners can inspect a history navigation
  it("intercepts same-document erasure links and independently redacts diagnostics", () => {
    const entry = installTicketEmailErase(window);
    cleanupErase = entry.cleanup;
    expect(entry.isolated).toBe(false);
    const path = `/tickets#erase-email-tickets=${"a".repeat(64)}`;
    window.history.pushState({ value: path }, "", path);
    expect(window.location.pathname).toBe("/ticket-email-erase");
    expect(window.location.hash).toBe("");
    expect(window.history.state).toBeNull();
    expect(document.activeElement?.textContent).not.toContain("aaaa");
    expect(stripTicketEmailCapability(path)).toBe("/tickets");
    expect(stripTicketEmailCapability("/tickets#other")).toBe("/tickets#other");
  });
});

// keep mailbox re-enablement explicit and account scoped
describe("email import re-enablement", () => {
  // reopening a ticket page must not undo a prior erasure
  it("calls the authorized action only after confirmation", async () => {
    const onResume = vi.fn().mockResolvedValue(undefined);
    const container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    // settle rendering without an automatic mutation
    await act(async () => {
      root?.render(<TicketEmailResume onResume={onResume} />);
      await Promise.resolve();
    });
    expect(onResume).not.toHaveBeenCalled();
    // require a deliberate click for the new generation
    await act(async () => {
      container.querySelector("button")?.click();
      await Promise.resolve();
    });
    expect(onResume).toHaveBeenCalledOnce();
    expect(container.querySelector('[role="status"]')?.textContent).toContain(
      "Future imports are enabled"
    );
  });
});

// development erasure must remain an explicit mailbox action rather than account deletion
describe("development retained mail erasure", () => {
  // loading the controls must not delete anything
  it("erases only after a click and explains existing wallet preservation", async () => {
    const onErase = vi.fn().mockResolvedValue(undefined);
    const container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await act(async () =>
      root?.render(<TicketEmailDevErase onErase={onErase} />)
    );
    expect(onErase).not.toHaveBeenCalled();
    await act(async () => container.querySelector("button")?.click());
    expect(onErase).toHaveBeenCalledTimes(1);
    expect(container.querySelector('[role="status"]')?.textContent).toContain(
      "Existing wallet tickets are unchanged"
    );
    expect(container.textContent).toContain(
      "does not delete your Ferry FYI account"
    );
  });

  // failures must not falsely promise erasure or expose provider errors
  it("keeps failures truthful and private", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    const onErase = vi
      .fn()
      .mockRejectedValue(new Error("private provider detail"));
    await act(async () =>
      root?.render(<TicketEmailDevErase onErase={onErase} />)
    );
    await act(async () => container.querySelector("button")?.click());
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      "Could not erase retained mail"
    );
    expect(container.textContent).not.toContain("private provider detail");
  });
});
