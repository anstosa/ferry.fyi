// @vitest-environment jsdom

import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@capacitor/share", () => ({
  Share: {
    canShare: vi.fn(() => Promise.resolve({ value: false })),
    share: vi.fn(),
  },
}));
vi.mock("@zxing/browser", () => ({
  BrowserQRCodeSvgWriter: class {
    // render test QR
    write(): SVGSVGElement {
      return document.createElementNS("http://www.w3.org/2000/svg", "svg");
    }
  },
}));

import { BarcodeOverlay } from "../../client/views/Tickets/BarcodeOverlay";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;
let root: Root | undefined;

// find confirmation dialog
const getDialog = (container: HTMLElement): HTMLElement => {
  const dialog = container.querySelector<HTMLElement>('[role="dialog"]');

  // missing dialog guard
  if (!dialog) {
    throw new Error("Could not find confirmation dialog");
  }
  return dialog;
};

// find confirmation control
const getConfirmButton = (dialog: HTMLElement): HTMLButtonElement => {
  const button = dialog.querySelector<HTMLButtonElement>(
    'button[aria-label="Confirm removal"]'
  );

  // missing control guard
  if (!button) {
    throw new Error("Could not find removal confirmation");
  }
  return button;
};

// render ticket overlay
const renderOverlay = async (
  container: HTMLElement,
  onDelete: () => Promise<void>,
  onClose = vi.fn()
): Promise<void> => {
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <BarcodeOverlay
        onClose={onClose}
        onDelete={onDelete}
        ticket={{ codeFormat: "qr", id: "ticket-1", type: "ticket" }}
      />
    );
    await Promise.resolve();
  });
};

// find the always-visible removal control
const getRemoveButton = (container: HTMLElement): HTMLButtonElement => {
  const removeButton = container.querySelector<HTMLButtonElement>(
    'button[aria-label="Remove saved item"]'
  );

  // missing removal guard
  if (!removeButton) {
    throw new Error("Could not find saved item removal");
  }
  return removeButton;
};

// open removal confirmation
const openRemovalConfirmation = (container: HTMLElement): void => {
  act(() => getRemoveButton(container).click());
};

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("ticket overlay deletion", () => {
  // avoid antialiasing seams where adjacent qr modules share fractional screen coordinates
  it("renders qr modules with crisp edges at responsive sizes", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    await renderOverlay(container, vi.fn().mockResolvedValue(undefined));
    expect(
      container
        .querySelector(".overflow-y-auto svg")
        ?.getAttribute("shape-rendering")
    ).toBe("crispEdges");
  });

  // keep the full code visible when the fixed header and footer leave a short scrollport
  it("sizes codes to the measured scrollport and releases resize observation", async () => {
    let resize: (() => void) | undefined;
    const observe = vi.fn();
    const disconnect = vi.fn();
    vi.stubGlobal(
      "ResizeObserver",
      class {
        // retain the browser callback for a later viewport resize
        constructor(callback: () => void) {
          resize = callback;
        }
        observe = observe;
        disconnect = disconnect;
      }
    );
    const height = vi
      .spyOn(HTMLElement.prototype, "clientHeight", "get")
      .mockReturnValue(149);
    const container = document.createElement("div");
    document.body.appendChild(container);
    await renderOverlay(container, vi.fn().mockResolvedValue(undefined));
    const code = container.querySelector<SVGElement>(".overflow-y-auto svg");
    const codeContainer = code?.parentElement;
    expect(
      codeContainer?.style.getPropertyValue("--ticket-code-max-size")
    ).toBe("115px");
    expect(code?.style.width).toContain("--ticket-code-max-size");
    expect(observe).toHaveBeenCalledWith(
      container.querySelector(".overflow-y-auto")
    );
    height.mockReturnValue(400);
    act(() => resize?.());
    expect(
      codeContainer?.style.getPropertyValue("--ticket-code-max-size")
    ).toBe("366px");
    act(() => root?.unmount());
    root = undefined;
    expect(disconnect).toHaveBeenCalledOnce();
  });

  // keep removal visible when long ticket details scroll and dark mode is active
  it("draws a text removal button outside the scroll area without deleting on open", async () => {
    const onDelete = vi.fn<() => Promise<void>>().mockResolvedValue(undefined);
    const onClose = vi.fn();
    const container = document.createElement("div");
    document.body.appendChild(container);
    await renderOverlay(container, onDelete, onClose);

    const button = getRemoveButton(container);
    expect(button.textContent?.trim()).toBe("Remove");
    expect(button.classList.contains("button-danger-text")).toBe(true);
    expect(button.classList.contains("button-danger")).toBe(false);
    expect(button.closest(".overflow-y-auto")).toBeNull();

    openRemovalConfirmation(container);
    expect(getDialog(container).textContent).toContain("Remove ticket?");
    expect(onDelete).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  // lookup recovery must not displace the barcode above the fold
  it("places automatic lookup recovery at the bottom of the scroll content", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    await renderOverlay(container, vi.fn().mockResolvedValue(undefined));
    const content = container.querySelector(".overflow-y-auto");
    const help = container.querySelector(
      '[aria-labelledby="ticket-lookup-error-title"]'
    );
    expect(content?.lastElementChild).toBe(help);
    expect(help?.querySelector("h3")?.textContent?.trim()).toBe(
      "Automatic lookup failed"
    );
    expect(help?.querySelector("p")?.textContent?.trim()).toBe(
      "Manually check ticket status:"
    );
    expect(content?.textContent).not.toContain("Keep brightness up");
    expect(content?.querySelector("svg")).not.toBeNull();
    expect(
      (content?.querySelector("svg")?.compareDocumentPosition(help!) ?? 0) &
        Node.DOCUMENT_POSITION_FOLLOWING
    ).not.toBe(0);
  });

  // cycling controls belong to the backdrop rather than the moving ticket card
  it("keeps arrows and swipe guidance outside the ticket card", async () => {
    const container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
    await act(async () => {
      root?.render(
        <BarcodeOverlay
          ticket={{ type: "ticket", id: "synthetic-qr", codeFormat: "qr" }}
          onClose={vi.fn()}
          onDelete={vi.fn().mockResolvedValue(undefined)}
          onNext={vi.fn()}
          total={2}
          position={1}
        />
      );
    });
    const card = container.querySelector('[style*="--ticket-swipe-offset"]');
    const navigation = container.querySelector(
      'nav[aria-label="Ticket navigation"]'
    );
    expect(navigation).not.toBeNull();
    expect(card?.contains(navigation)).toBe(false);
    expect(container.firstElementChild?.contains(navigation)).toBe(true);
    expect(navigation?.textContent).toContain(
      "Swipe or click to switch tickets"
    );
    expect(
      card?.querySelector('button[aria-label="Remove saved item"]')
    ).not.toBeNull();
  });

  // verify retryable deletion failure
  it("keeps the confirmation open and allows retry after deletion fails", async () => {
    const failure = new Error("metadata update failed");
    const onDelete = vi
      .fn<() => Promise<void>>()
      .mockRejectedValueOnce(failure)
      .mockResolvedValueOnce(undefined);
    const onClose = vi.fn();
    const container = document.createElement("div");
    document.body.appendChild(container);
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    await renderOverlay(container, onDelete, onClose);
    openRemovalConfirmation(container);

    await act(async () => {
      getConfirmButton(getDialog(container)).click();
      await Promise.resolve();
    });

    expect(onDelete).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
    const retryDialog = getDialog(container);
    expect(retryDialog.getAttribute("aria-modal")).toBe("true");
    expect(retryDialog.querySelector('[role="alert"]')).not.toBeNull();
    expect(getConfirmButton(retryDialog).disabled).toBe(false);

    await act(async () => {
      getConfirmButton(retryDialog).click();
      await Promise.resolve();
    });

    expect(onDelete).toHaveBeenCalledTimes(2);
    expect(container.querySelector('[role="dialog"]')).toBeNull();
  });

  // verify pending deletion lock
  it("keeps confirmation open and blocks duplicate deletion while pending", async () => {
    let finishDelete: (() => void) | undefined;
    const onDelete = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          finishDelete = resolve;
        })
    );
    const container = document.createElement("div");
    document.body.appendChild(container);
    await renderOverlay(container, onDelete);
    openRemovalConfirmation(container);

    await act(async () => {
      getConfirmButton(getDialog(container)).click();
      await Promise.resolve();
    });

    const pendingDialog = getDialog(container);
    const pendingButton = getConfirmButton(pendingDialog);
    expect(pendingButton.disabled).toBe(true);
    expect(pendingDialog).not.toBeNull();
    pendingButton.click();
    expect(onDelete).toHaveBeenCalledTimes(1);

    await act(async () => {
      finishDelete?.();
      await Promise.resolve();
    });

    expect(container.querySelector('[role="dialog"]')).toBeNull();
  });
});
