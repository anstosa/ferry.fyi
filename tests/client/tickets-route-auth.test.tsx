// @vitest-environment jsdom

import React, { act, Suspense } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { TicketsRoute } from "../../client/routes";

const auth = vi.hoisted(() => ({ isLoading: false, isAuthenticated: false }));
const renderTools = vi.hoisted(() => vi.fn());

vi.mock("@auth0/auth0-react", () => ({
  // model only the auth state the route consumes
  useAuth0: () => auth,
}));
vi.mock("~/components/SeoHelmet", () => ({ SeoHelmet: () => null }));
vi.mock("~/views/Tickets", () => ({
  // detect any wallet tools mounted before sign-in
  Tickets: () => {
    renderTools();
    return <button type="button">Upload ticket PDF</button>;
  },
}));

globalThis.IS_REACT_ACT_ENVIRONMENT = true;
let root: Root | undefined;

// expose the destination without loading a real identity provider
const LoginTarget = () => {
  const { pathname, search } = useLocation();
  return <output>{pathname + search}</output>;
};

// exercise the signed-in, resolving and anonymous route branches
const mountTickets = async () => {
  const container = document.createElement("div");
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <MemoryRouter initialEntries={["/tickets"]}>
        <Suspense fallback={null}>
          <Routes>
            <Route path="/tickets" element={<TicketsRoute />} />
            <Route path="/login" element={<LoginTarget />} />
          </Routes>
        </Suspense>
      </MemoryRouter>
    );
  });
  return container;
};

describe("Tickets route authentication", () => {
  // isolate auth state and wallet mount evidence
  beforeEach(() => {
    auth.isLoading = false;
    auth.isAuthenticated = false;
    vi.clearAllMocks();
  });

  // release every fixture route
  afterEach(() => act(() => root?.unmount()));

  // do not instantiate scanner or wallet components during auth resolution
  it("keeps tools hidden while authentication resolves", async () => {
    auth.isLoading = true;
    const container = await mountTickets();
    expect(container.textContent).toContain("Ferry tickets, ready to scan");
    expect(renderTools).not.toHaveBeenCalled();
  });

  // show guests the public page with only the fixed sign-in return target
  it("shows guests the public page without mounting any ticket tools", async () => {
    const container = await mountTickets();
    expect(container.textContent).toContain("Buy Tickets");
    expect(
      container
        .querySelector('a[href="/login?returnTo=tickets"]')
        ?.textContent?.trim()
    ).toBe("Sign in to save tickets");
    expect(renderTools).not.toHaveBeenCalled();
  });

  // allow the widget once auth has resolved to a signed-in user
  it("mounts ticket tools for signed-in visitors", async () => {
    auth.isAuthenticated = true;
    const container = await mountTickets();
    await vi.waitFor(() => {
      expect(container.textContent).toContain("Upload ticket PDF");
    });
    expect(renderTools).toHaveBeenCalled();
  });
});
