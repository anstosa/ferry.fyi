// @vitest-environment jsdom

import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@capacitor/share", () => ({
  Share: {
    canShare: vi.fn().mockResolvedValue({ value: false }),
    share: vi.fn(),
  },
}));
vi.mock("@zxing/browser", () => ({
  BrowserQRCodeSvgWriter: class {
    // use a decorative svg without exposing fixture ticket data
    write(): SVGSVGElement {
      return document.createElementNS("http://www.w3.org/2000/svg", "svg");
    }
  },
}));

import { BarcodeOverlay } from "../../client/views/Tickets/BarcodeOverlay";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;
const PEEK_KEY = "ticket-swipe-peek-v1";
let root: Root | undefined;
let container: HTMLDivElement;
const previous = vi.fn();
const next = vi.fn();
const close = vi.fn();
const onDelete = vi.fn().mockResolvedValue(undefined);
const animate = vi.fn((_frames: Keyframe[]) => ({
  cancel: vi.fn(),
  onfinish: null as (() => void) | null,
  oncancel: null as (() => void) | null,
}));
const originalAnimate = Object.getOwnPropertyDescriptor(
  HTMLElement.prototype,
  "animate"
);

// create a real overlay with controlled navigation and no provider effects
const render = async (
  options: {
    position?: number;
    total?: number;
    hasPrevious?: boolean;
    hasNext?: boolean;
    key?: string;
    focus?: "previous" | "next";
    nextAction?: () => void;
  } = {}
): Promise<void> => {
  const {
    position = 2,
    total = 3,
    hasPrevious = true,
    hasNext = true,
    key = "ticket",
    focus,
    nextAction = next,
  } = options;
  await act(async () => {
    root?.render(
      <BarcodeOverlay
        key={key}
        initialNavigationFocus={focus}
        onClose={close}
        onDelete={onDelete}
        onNext={hasNext ? nextAction : undefined}
        onPrevious={hasPrevious ? previous : undefined}
        position={position}
        ticket={{ codeFormat: "qr", id: key, type: "ticket" }}
        total={total}
      />
    );
  });
};

// use the actual swipe surface instead of interacting with a separate fake component
const card = (): HTMLElement =>
  container.querySelector<HTMLElement>('[style*="--ticket-swipe-offset"]')!;

// dispatch a normalized pointer event for jsdom versions with or without PointerEvent
const pointer = (
  target: Element,
  type: string,
  x: number,
  y: number,
  pointerId = 1,
  isPrimary = true
): void => {
  const event = new MouseEvent(type, {
    bubbles: true,
    cancelable: true,
    button: 0,
    clientX: x,
    clientY: y,
  });
  Object.defineProperties(event, {
    pointerId: { value: pointerId },
    isPrimary: { value: isPrimary },
    pointerType: { value: "touch" },
  });
  target.dispatchEvent(event);
};

// drive a complete primary pointer sequence along the card
const swipe = (fromX: number, toX: number, fromY = 100, toY = 100): void => {
  act(() => {
    pointer(card(), "pointerdown", fromX, fromY);
    pointer(card(), "pointermove", toX, toY);
    pointer(card(), "pointerup", toX, toY);
  });
};

// finish the active browser animation as a real finish event would
const finishMotion = (): void => {
  act(() => animate.mock.results.at(-1)?.value.onfinish?.());
};

// allow both outgoing completion and recovery when a spy callback renders no replacement
const settleWithoutSwap = (): void => {
  act(() => vi.advanceTimersByTime(500));
};

// find the explicit accessible control which mirrors each gesture
const button = (label: string): HTMLButtonElement =>
  container.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!;

// isolate the wallet and animation preferences per test
beforeEach(() => {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  localStorage.clear();
  vi.useFakeTimers();
  vi.stubGlobal("matchMedia", vi.fn().mockReturnValue({ matches: false }));
  Object.defineProperty(HTMLElement.prototype, "animate", {
    configurable: true,
    value: animate,
  });
});

// clear all mocked timing and animation state between opens
afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container.remove();
  vi.clearAllTimers();
  vi.useRealTimers();
  vi.clearAllMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  // the test must not install Web Animations for other suites
  if (originalAnimate) {
    Object.defineProperty(HTMLElement.prototype, "animate", originalAnimate);
  } else {
    Reflect.deleteProperty(HTMLElement.prototype, "animate");
  }
});

describe("ticket viewer navigation", () => {
  // confirm physical movement, adjacent direction and synthesized click suppression
  it("swipes left and right without closing the viewer", async () => {
    await render();
    act(() => {
      pointer(card(), "pointerdown", 200, 100);
      pointer(card(), "pointermove", 110, 104);
    });
    expect(
      Number.parseFloat(card().style.getPropertyValue("--ticket-swipe-offset"))
    ).toBeCloseTo(-59.4);
    act(() => pointer(card(), "pointerup", 110, 104));
    expect(next).not.toHaveBeenCalled();
    settleWithoutSwap();
    expect(next).toHaveBeenCalledOnce();
    // a browser click after pointer capture can land on the backdrop
    act(() => {
      container.firstElementChild?.dispatchEvent(
        new MouseEvent("click", {
          bubbles: true,
          cancelable: true,
          detail: 1,
        })
      );
    });
    expect(close).not.toHaveBeenCalled();
    swipe(100, 200);
    settleWithoutSwap();
    expect(previous).toHaveBeenCalledOnce();
    expect(card().style.getPropertyValue("--ticket-swipe-offset")).toBe("0px");
  });

  // opening the next ticket replaces the component before the browser sends its click
  it("keeps the new ticket open after a swipe remounts the viewer", async () => {
    // model the keyed viewer and stable wallet state used by the ticket page
    const WalletViewer = () => {
      const [active, setActive] = React.useState<{
        position: number;
        direction?: "next" | "previous";
      }>({ position: 1 });
      const { position, direction } = active;
      return (
        <BarcodeOverlay
          key={position}
          arrivalDirection={direction}
          onClose={close}
          onDelete={onDelete}
          onNext={
            position === 1
              ? () => setActive({ position: 2, direction: "next" })
              : undefined
          }
          onPrevious={
            position === 2
              ? () => setActive({ position: 1, direction: "previous" })
              : undefined
          }
          position={position}
          ticket={{
            codeFormat: "qr",
            id: `ticket-${position}`,
            type: "ticket",
          }}
          total={2}
        />
      );
    };
    await act(async () => root?.render(<WalletViewer />));
    swipe(220, 100);
    finishMotion();
    expect(container.textContent).toContain("Ticket 2 of 2");
    const backdrop = container.firstElementChild!;
    act(() => {
      backdrop.dispatchEvent(
        new MouseEvent("click", { bubbles: true, detail: 1 })
      );
    });
    expect(close).not.toHaveBeenCalled();
    act(() => {
      pointer(backdrop, "pointerdown", 1, 1);
      pointer(backdrop, "pointerup", 1, 1);
      backdrop.dispatchEvent(
        new MouseEvent("click", { bubbles: true, detail: 1 })
      );
    });
    expect(close).toHaveBeenCalledOnce();
  });

  // slide the old and replacement tickets separately without overlapping navigation
  it("animates next and previous arrow presses in the corresponding swipe direction", async () => {
    // reflect the wallet's keyed replacement without mounting a second barcode
    const WalletViewer = () => {
      const [active, setActive] = React.useState<{
        position: number;
        direction?: "next" | "previous";
      }>({ position: 1 });
      const { position, direction } = active;
      return (
        <BarcodeOverlay
          key={position}
          arrivalDirection={direction}
          onClose={close}
          onDelete={onDelete}
          onNext={
            position === 1
              ? () => setActive({ position: 2, direction: "next" })
              : undefined
          }
          onPrevious={
            position === 2
              ? () => setActive({ position: 1, direction: "previous" })
              : undefined
          }
          position={position}
          ticket={{
            codeFormat: "qr",
            id: `animated-ticket-${position}`,
            type: "ticket",
          }}
          total={2}
        />
      );
    };
    await act(async () => root?.render(<WalletViewer />));
    act(() => {
      button("Next ticket").click();
      button("Next ticket").click();
    });
    expect(container.textContent).toContain("Ticket 1 of 2");
    expect(animate).toHaveBeenCalledOnce();
    expect(animate.mock.calls[0]?.[0]).toEqual([
      { transform: "translateX(0px)" },
      { transform: "translateX(calc(-100% - 24px))" },
    ]);
    finishMotion();
    expect(container.textContent).toContain("Ticket 2 of 2");
    expect(animate.mock.calls[1]?.[0]).toEqual([
      { transform: "translateX(calc(100% + 24px))" },
      { transform: "translateX(0px)" },
    ]);
    act(() => button("Previous ticket").click());
    expect(animate).toHaveBeenCalledTimes(2);
    finishMotion();
    act(() => button("Previous ticket").click());
    expect(container.textContent).toContain("Ticket 2 of 2");
    expect(animate.mock.calls[2]?.[0]?.at(-1)).toEqual({
      transform: "translateX(calc(100% + 24px))",
    });
    finishMotion();
    expect(container.textContent).toContain("Ticket 1 of 2");
    expect(animate.mock.calls[3]?.[0]?.[0]).toEqual({
      transform: "translateX(calc(-100% - 24px))",
    });
    finishMotion();
    act(() => vi.advanceTimersByTime(500));
    expect(animate).toHaveBeenCalledTimes(4);
  });

  // unrelated wallet opens cannot adopt a direction from an earlier pending swap
  it("does not animate an unrelated ticket opened at the animation handoff", async () => {
    await render();
    act(() => button("Next ticket").click());
    finishMotion();
    expect(next).toHaveBeenCalledOnce();
    await render({ key: "manual-open-during-swap" });
    expect(animate).toHaveBeenCalledOnce();
    expect(button("Next ticket").getAttribute("aria-disabled")).toBeNull();
  });

  // keep arrow navigation working in browsers without Web Animations
  it("navigates immediately when a slide is unavailable", async () => {
    Reflect.deleteProperty(HTMLElement.prototype, "animate");
    await render();
    act(() => button("Next ticket").click());
    expect(next).toHaveBeenCalledOnce();
    expect(animate).not.toHaveBeenCalled();
  });

  // reject callbacks whose outgoing ticket was closed or lost its neighbor
  it("cancels late completion after unmount or neighbor removal", async () => {
    await render();
    act(() => button("Next ticket").click());
    const firstAnimation = animate.mock.results[0]?.value;
    const staleFinish = firstAnimation?.onfinish;
    await render({ hasNext: false });
    act(() => staleFinish?.());
    settleWithoutSwap();
    expect(firstAnimation?.cancel).toHaveBeenCalledOnce();
    expect(next).not.toHaveBeenCalled();

    await render({ hasNext: true });
    act(() => button("Next ticket").click());
    const openAnimation = animate.mock.results.at(-1)?.value;
    const finishAfterClose = openAnimation?.onfinish;
    await act(async () => root?.render(null));
    act(() => finishAfterClose?.());
    settleWithoutSwap();
    expect(openAnimation?.cancel).toHaveBeenCalledOnce();
    expect(next).not.toHaveBeenCalled();
  });

  // observe the latest committed direction callback and beat duplicate finish signals
  it("settles once through the fallback using the current neighbor", async () => {
    const updatedNext = vi.fn();
    await render();
    act(() => button("Next ticket").click());
    const lateFinish = animate.mock.results[0]?.value.onfinish;
    await render({ nextAction: updatedNext });
    settleWithoutSwap();
    act(() => lateFinish?.());
    expect(updatedNext).toHaveBeenCalledOnce();
    expect(next).not.toHaveBeenCalled();
  });

  // vertical intent, short drags, and actions are not navigation gestures
  it("allows detail scroll and ignores short or interactive starts", async () => {
    await render();
    act(() => {
      pointer(card(), "pointerdown", 150, 100);
      pointer(card(), "pointermove", 155, 140);
      pointer(card(), "pointermove", 50, 180);
      pointer(card(), "pointerup", 50, 180);
    });
    swipe(150, 120);
    act(() => {
      pointer(button("Remove saved item"), "pointerdown", 200, 100);
      pointer(card(), "pointermove", 100, 100);
      pointer(card(), "pointerup", 100, 100);
    });
    expect(previous).not.toHaveBeenCalled();
    expect(next).not.toHaveBeenCalled();
    expect(card().style.getPropertyValue("--ticket-swipe-offset")).toBe("0px");
  });

  // interrupt a horizontal drag for zoom and honor browser pointer cancellations
  it("does not navigate after multitouch or cancellation", async () => {
    await render();
    act(() => {
      pointer(card(), "pointerdown", 200, 100);
      pointer(card(), "pointermove", 150, 100);
      pointer(card(), "pointerdown", 130, 140, 2, false);
      pointer(card(), "pointerup", 70, 100);
    });
    act(() => {
      pointer(card(), "pointerdown", 200, 100);
      pointer(card(), "pointermove", 150, 100);
      pointer(card(), "pointercancel", 100, 100);
      pointer(card(), "pointerup", 70, 100);
    });
    expect(next).not.toHaveBeenCalled();
    expect(card().style.getPropertyValue("--ticket-swipe-offset")).toBe("0px");
  });

  // a real touch starts captured by its child until the viewer takes over
  it("ignores descendant capture transfer but cancels if the viewer loses capture", async () => {
    await render();
    const backdrop = container.firstElementChild!;
    const details = card().querySelector(".overflow-y-auto")!;
    Object.defineProperty(backdrop, "setPointerCapture", {
      value: vi.fn(() => pointer(details, "lostpointercapture", 145, 100)),
    });
    act(() => {
      pointer(details, "pointerdown", 200, 100);
      pointer(details, "pointermove", 145, 100);
      pointer(backdrop, "pointerup", 100, 100);
    });
    settleWithoutSwap();
    expect(next).toHaveBeenCalledOnce();
    act(() => {
      pointer(details, "pointerdown", 200, 100);
      pointer(details, "pointermove", 145, 100);
      pointer(backdrop, "lostpointercapture", 145, 100);
      pointer(backdrop, "pointerup", 100, 100);
    });
    expect(next).toHaveBeenCalledOnce();
  });

  // suppress a canceled pinch's delayed click without blocking the next real tap
  it("does not close after a slow multitouch release", async () => {
    await render();
    const backdrop = container.firstElementChild!;
    act(() => {
      pointer(card(), "pointerdown", 200, 100);
      pointer(card(), "pointermove", 145, 100);
      pointer(card(), "pointerdown", 130, 140, 2, false);
      vi.advanceTimersByTime(750);
      pointer(backdrop, "pointerup", 80, 100);
      backdrop.dispatchEvent(
        new MouseEvent("click", { bubbles: true, detail: 1 })
      );
    });
    expect(close).not.toHaveBeenCalled();
    expect(next).not.toHaveBeenCalled();
    act(() => {
      pointer(backdrop, "pointerdown", 1, 1);
      pointer(backdrop, "pointerup", 1, 1);
      backdrop.dispatchEvent(
        new MouseEvent("click", { bubbles: true, detail: 1 })
      );
    });
    expect(close).toHaveBeenCalledOnce();
  });

  // keep first/last navigation bounded and expose a keyboard/button alternative
  it("does not wrap and provides previous/next buttons and arrow keys", async () => {
    await render({ position: 1, total: 2, hasPrevious: false });
    expect(container.textContent).toContain("Ticket 1 of 2");
    expect(button("Previous ticket").disabled).toBe(true);
    swipe(100, 190);
    expect(previous).not.toHaveBeenCalled();
    act(() => button("Next ticket").click());
    settleWithoutSwap();
    expect(next).toHaveBeenCalledOnce();
    act(() =>
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }))
    );
    settleWithoutSwap();
    expect(next).toHaveBeenCalledTimes(2);
    await render({ position: 2, total: 2, hasNext: false, key: "last" });
    expect(button("Next ticket").disabled).toBe(true);
    swipe(200, 100);
    expect(next).toHaveBeenCalledTimes(2);
    act(() =>
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft" }))
    );
    settleWithoutSwap();
    expect(previous).toHaveBeenCalledOnce();
  });

  // restore focus after a keyed ticket replacement without focusing a hidden edge control
  it("focuses the requested control or the other available direction", async () => {
    await render({ focus: "next" });
    expect(document.activeElement).toBe(button("Next ticket"));
    await render({ position: 3, hasNext: false, key: "last", focus: "next" });
    expect(document.activeElement).toBe(button("Previous ticket"));
    await render({
      total: 1,
      hasNext: false,
      hasPrevious: false,
      key: "only",
      focus: "next",
    });
    expect(document.activeElement?.getAttribute("aria-label")).toBe(
      "Close ticket"
    );
  });

  // give the actual scroll area the same touch-action policy as the gesture surface
  it("permits native vertical scrolling and pinch gestures inside the card", async () => {
    await render();
    expect(card().classList.contains("touch-pan-y")).toBe(true);
    expect(card().classList.contains("touch-pinch-zoom")).toBe(true);
    const details = card().querySelector(".overflow-y-auto");
    expect(details?.classList.contains("touch-pan-y")).toBe(true);
    expect(details?.classList.contains("touch-pinch-zoom")).toBe(true);
    const header = card().querySelector("h2")?.closest(".overflow-hidden");
    expect(header?.classList.contains("touch-pan-y")).toBe(true);
    expect(header?.classList.contains("touch-pinch-zoom")).toBe(true);
  });

  // preserve arrow handling in editable fields and lock navigation in confirmations
  it("ignores text editing and keeps the confirmed ticket in place", async () => {
    await render();
    const input = document.createElement("input");
    card().append(input);
    act(() =>
      input.dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true })
      )
    );
    expect(next).not.toHaveBeenCalled();
    act(() => button("Remove saved item").click());
    expect(container.querySelector('[role="dialog"]')?.textContent).toContain(
      "Remove ticket?"
    );
    expect(button("Next ticket").disabled).toBe(true);
    expect(button("Previous ticket").disabled).toBe(true);
    swipe(200, 100);
    act(() =>
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft" }))
    );
    expect(next).not.toHaveBeenCalled();
    expect(previous).not.toHaveBeenCalled();
    expect(onDelete).not.toHaveBeenCalled();
  });

  // skip single-ticket opens and persist only a versioned hint sentinel
  it("peeks once on the first multi-ticket open, including from the last ticket", async () => {
    await render({ total: 1, hasPrevious: false, hasNext: false });
    act(() => vi.advanceTimersByTime(1000));
    expect(localStorage.getItem(PEEK_KEY)).toBeNull();
    expect(animate).not.toHaveBeenCalled();
    await render({ position: 2, total: 2, hasNext: false, key: "last" });
    act(() => vi.advanceTimersByTime(300));
    expect(animate).toHaveBeenCalledOnce();
    expect(animate.mock.calls[0]?.[0]).toContainEqual({
      transform: "translateX(34px)",
    });
    expect(localStorage.getItem(PEEK_KEY)).toBe("1");
    expect(localStorage.length).toBe(1);
    await render({ position: 1, total: 2, hasPrevious: false, key: "first" });
    act(() => vi.advanceTimersByTime(1000));
    expect(animate).toHaveBeenCalledOnce();
  });

  // users who choose reduced motion still get a visible explanation and controls
  it("substitutes static guidance for the peek in reduced motion", async () => {
    vi.mocked(window.matchMedia).mockReturnValue({
      matches: true,
    } as MediaQueryList);
    await render();
    act(() => vi.advanceTimersByTime(300));
    expect(animate).not.toHaveBeenCalled();
    expect(container.textContent).toContain("Swipe or click to switch tickets");
    expect(localStorage.getItem(PEEK_KEY)).toBe("1");
    swipe(200, 100);
    expect(next).toHaveBeenCalledOnce();
  });

  // normal keyboard interaction and changing neighbors cancel stale guidance
  it("cancels a queued hint on Tab and drops the peek when the edge changes", async () => {
    await render();
    act(() =>
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab" }))
    );
    act(() => vi.advanceTimersByTime(1000));
    expect(animate).not.toHaveBeenCalled();
    await render({ key: "new-ticket" });
    act(() => vi.advanceTimersByTime(300));
    expect(
      container.querySelector(".pointer-events-none.col-start-1")
    ).not.toBeNull();
    const animation = animate.mock.results[0]?.value;
    await render({ key: "new-ticket", hasNext: false });
    expect(animation?.cancel).toHaveBeenCalledOnce();
    expect(
      container.querySelector(".pointer-events-none.col-start-1")
    ).toBeNull();
  });

  // don't move a card under the user's finger after they start interacting
  it("cancels a scheduled or running peek on interaction", async () => {
    await render();
    act(() => pointer(card(), "pointerdown", 160, 100));
    act(() => vi.advanceTimersByTime(1000));
    expect(animate).not.toHaveBeenCalled();
    expect(localStorage.getItem(PEEK_KEY)).toBeNull();
    await render({ key: "second-open" });
    act(() => vi.advanceTimersByTime(300));
    const animation = animate.mock.results[0]?.value;
    expect(animation).toBeDefined();
    act(() => pointer(card(), "pointerdown", 160, 100));
    expect(animation?.cancel).toHaveBeenCalledOnce();
  });

  // storage denial must not turn every opened ticket into a repeat tutorial
  it("shows the hint once in memory when local storage is unavailable", async () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("storage is blocked");
    });
    await render({ key: "blocked-storage-first" });
    act(() => vi.advanceTimersByTime(300));
    expect(animate).toHaveBeenCalledOnce();
    await render({ key: "blocked-storage-second" });
    act(() => vi.advanceTimersByTime(300));
    expect(animate).toHaveBeenCalledOnce();
  });
});
