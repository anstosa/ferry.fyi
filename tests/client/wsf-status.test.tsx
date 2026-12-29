// @vitest-environment jsdom
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiError, processResponse, useWSF } from "../../client/lib/api";

// render the upstream warning without parent updates
const Status = () => <output>{JSON.stringify(useWSF().offline)}</output>;

// deliver one upstream status envelope
const respond = (wsfStatus: unknown) =>
  processResponse({ data: { body: {}, wsfStatus }, status: 200 });

describe("WSF status subscriptions", () => {
  let root: Root | undefined;

  // enable react test updates
  beforeEach(() => vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true));

  // release subscribers and restore upstream status
  afterEach(() => {
    act(() => root?.unmount());
    root = undefined;
    document.body.innerHTML = "";
    respond({ offline: false });
    vi.unstubAllGlobals();
  });

  // prove outage and recovery reach every mounted consumer
  it("updates mounted consumers when requests report an outage and recovery", async () => {
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    await act(() =>
      root?.render(
        <>
          <Status />
          <Status />
        </>
      )
    );
    expect(container.textContent).toBe("falsefalse");

    await act(() => respond({ offline: true }));
    expect(container.textContent).toBe("truetrue");

    await act(() => respond({ offline: false }));
    expect(container.textContent).toBe("falsefalse");
  });

  // retain valid status through malformed and failed responses
  it("starts with the latest response and ignores invalid or failed updates", async () => {
    respond({ offline: true });
    const container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    await act(() => root?.render(<Status />));
    expect(container.textContent).toBe("true");

    await act(() => respond({ offline: "false" }));
    expect(container.textContent).toBe("true");
    await act(() => respond(undefined));
    expect(container.textContent).toBe("true");

    // failed requests cannot publish a recovery status
    await act(() => {
      expect(() =>
        processResponse({
          data: { body: {}, wsfStatus: { offline: false } },
          status: 503,
        })
      ).toThrow(ApiError);
    });
    expect(container.textContent).toBe("true");

    await act(() => respond({ offline: false }));
    expect(container.textContent).toBe("false");
  });
});
