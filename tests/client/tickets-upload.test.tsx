// @vitest-environment jsdom

import { Provider } from "jotai";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mock = vi.hoisted(() => ({
  parsePdf: vi.fn(),
  post: vi.fn(),
  query: {} as Record<string, string>,
  refreshUser: vi.fn().mockResolvedValue(undefined),
  getAccessToken: vi.fn().mockResolvedValue("account-token"),
  lookup: vi.fn().mockRejectedValue(new Error("Offline")),
  save: vi.fn().mockResolvedValue(undefined),
  account: {
    isAuthenticated: false,
    user: null as null | {
      user_id: string;
      app_metadata?: { emailImportedTickets: string[] };
    },
    tickets: undefined as string[] | undefined,
  },
}));

vi.mock("~/lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../client/lib/api")>()),
  get: mock.lookup,
  post: mock.post,
  postTicketPdf: mock.parsePdf,
  postTicketWalletCommand: mock.save,
}));
vi.mock("~/lib/user", () => ({
  useUser: () => [
    mock.account,
    { getAccessToken: mock.getAccessToken, refreshUser: mock.refreshUser },
  ],
}));
vi.mock("~/lib/device", () => ({
  useDevice: () => ({ isNativeMobile: false, operatingSystem: "linux" }),
}));
vi.mock("~/lib/browser", () => ({ useQuery: () => mock.query }));
vi.mock("~/lib/favoriteRoutes", () => ({ useFavoriteRoutes: () => [[]] }));
vi.mock("~/lib/terminals", () => ({ useTerminals: () => ({ terminals: [] }) }));
vi.mock("~/components/AppTeaser", () => ({ AppTeaser: () => null }));
vi.mock("~/components/SeoHelmet", () => ({ SeoHelmet: () => null }));
vi.mock("~/components/Page", () => ({
  Page: ({ children }: React.PropsWithChildren) => <main>{children}</main>,
}));
vi.mock("~/views/Tickets/LoginPrompt", () => ({ LoginPrompt: () => null }));
vi.mock("~/views/Tickets/Ticket", () => ({
  Ticket: ({
    ticket,
    onClick,
  }: {
    ticket: { id: string; name?: string };
    onClick: () => void;
  }) => (
    <li>
      <button
        type="button"
        data-code={ticket.id}
        data-name={ticket.name ?? ""}
        onClick={onClick}
      >
        {ticket.id}
      </button>
    </li>
  ),
}));
vi.mock("~/views/Tickets/BarcodeOverlay", () => ({
  BarcodeOverlay: ({
    onDelete,
    ticket,
    onPrevious,
    onNext,
    position = 1,
    total = 1,
  }: {
    onDelete: (ticket: { id: string }) => Promise<void>;
    ticket: { id: string };
    onPrevious?: () => void;
    onNext?: () => void;
    position?: number;
    total?: number;
  }) => (
    <div data-viewer-code={ticket.id}>
      <output id="viewer-position">
        {position} of {total}
      </output>
      <button
        type="button"
        aria-label="Previous ticket"
        disabled={!onPrevious}
        onClick={onPrevious}
      >
        Previous
      </button>
      <button
        type="button"
        aria-label="Next ticket"
        disabled={!onNext}
        onClick={onNext}
      >
        Next
      </button>
      <button
        type="button"
        id="delete-test-ticket"
        onClick={() => onDelete(ticket)}
      >
        Remove ticket
      </button>
    </div>
  ),
}));
vi.mock("@capacitor-community/keep-awake", () => ({
  KeepAwake: {
    keepAwake: vi.fn(async () => undefined),
    allowSleep: vi.fn(async () => undefined),
  },
}));
vi.mock("@zxing/browser", () => ({
  BrowserCodeReader: {},
  BrowserMultiFormatReader: class {
    hints = new Map();
    // native detections supplement empty synthetic canvas crops in these wallet tests
    decodeFromCanvas() {
      throw new Error("no extra code");
    }
  },
}));
vi.mock("@zxing/library", () => ({
  BarcodeFormat: { CODE_128: 1, QR_CODE: 2 },
  DecodeHintType: { POSSIBLE_FORMATS: 1 },
}));
vi.mock("jsqr", () => ({ default: () => null }));

import { KeepAwake } from "@capacitor-community/keep-awake";

import { ApiError } from "../../client/lib/api";
import { Tickets } from "../../client/views/Tickets";

const FIRST = "1110002223334445556667";
const SECOND = "1110002223334445556668";
const LINK = "https://example.test/ticket?VisualID=990000111";
// the server's import of two codes, one of which the wallet already held
const IMPORTED = {
  tickets: [FIRST, `qr:${encodeURIComponent(LINK)}`],
  added: 1,
  pageCount: 2,
  partial: false,
};
globalThis.IS_REACT_ACT_ENVIRONMENT = true;
let root: Root | undefined;

// mount the actual picker and storage updates in an isolated wallet
const renderWallet = async (): Promise<HTMLElement> => {
  const container = document.createElement("div");
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <Provider>
        <Tickets />
      </Provider>
    );
  });
  return container;
};

// emulate a selected file, defaulting to a pdf without a mime type
const chooseFile = async (
  container: HTMLElement,
  file = new File(["test bytes"], "tickets.PDF")
): Promise<void> => {
  const input = container.querySelector<HTMLInputElement>(
    '[aria-label="Upload Image or PDF"]'
  );
  // require the accessible upload tool and selectable image and pdf types
  if (!input) {
    throw new Error("Missing ticket upload input");
  }
  expect(input.accept).toBe(
    process.env.TICKET_PDF_UPLOAD_ENABLED === "1"
      ? "application/pdf,image/*,.pdf"
      : "image/*"
  );
  Object.defineProperty(input, "files", {
    configurable: true,
    value: [file],
  });
  await act(async () => {
    input.dispatchEvent(new Event("change", { bubbles: true }));
  });
};

// substitute a local image fixture for legacy pdf-to-code wallet scenarios
const chooseImage = async (
  container: HTMLElement,
  codes = [FIRST, SECOND]
): Promise<void> => {
  vi.stubGlobal(
    "createImageBitmap",
    vi.fn().mockResolvedValue({ close: vi.fn() })
  );
  vi.stubGlobal(
    "BarcodeDetector",
    class {
      // expose decoded fixture codes without real ticket content
      async detect() {
        // convert each synthetic code into a scanner result
        return codes.map((rawValue) => ({ rawValue, format: "code_128" }));
      }
    }
  );
  await chooseFile(
    container,
    new File(["synthetic image"], "ticket.png", { type: "image/png" })
  );
  await vi.waitFor(async () => {
    await act(async () => new Promise((resolve) => setTimeout(resolve, 10)));
    expect(container.querySelectorAll("[data-code]")).toHaveLength(
      codes.length
    );
  });
};

// let an awaited upload and its wallet refresh settle
const settle = async (): Promise<void> => {
  await act(async () => new Promise((resolve) => setTimeout(resolve, 10)));
};

describe("ticket wallet upload", () => {
  // expose pdf input only in a build with its parser configured
  beforeEach(() => {
    vi.stubEnv("TICKET_PDF_UPLOAD_ENABLED", "1");
    const OriginalURL = URL;
    vi.stubGlobal(
      "URL",
      class extends OriginalURL {
        // expose no fixture pixel content through urls
        static createObjectURL = () => "blob:synthetic-wallet-image";
        static revokeObjectURL = () => undefined;
      }
    );
    vi.stubGlobal(
      "Image",
      class {
        naturalWidth = 100;
        naturalHeight = 100;
        onload?: () => void;
        // model asynchronous local image loading for supplemental crop scans
        set src(value: string) {
          if (value) queueMicrotask(() => this.onload?.());
        }
      }
    );
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(
      () =>
        ({
          drawImage: vi.fn(),
          putImageData: vi.fn(),
          imageSmoothingEnabled: false,
          getImageData: () => ({
            width: 8,
            height: 8,
            data: new Uint8ClampedArray(256),
          }),
        }) as unknown as CanvasRenderingContext2D
    );
  });

  // restore the isolated wallet after each browser scenario
  afterEach(async () => {
    await act(async () => root?.unmount());
    root = undefined;
    localStorage.clear();
    mock.parsePdf.mockReset();
    mock.account.isAuthenticated = false;
    mock.account.user = null;
    mock.account.tickets = undefined;
    mock.query = {};
    vi.clearAllMocks();
    vi.restoreAllMocks();
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  // name both supported formats alongside the image and pdf icons
  it("labels the upload tool and displays two unclipped file-type icons", async () => {
    const container = await renderWallet();
    const label = container
      .querySelector('[aria-label="Upload Image or PDF"]')
      ?.closest("label");
    expect(label?.textContent).toContain("Image or PDF");
    const icons = label?.querySelector('[aria-hidden="true"]');
    expect(icons?.classList.contains("inline-flex")).toBe(true);
    expect(icons?.querySelectorAll("svg")).toHaveLength(2);
    expect(icons?.querySelector('[style*="clip-path"]')).toBeNull();
  });

  // removing recovery controls must not undo prior mailbox erasure
  it("omits email re-enablement even for a signed-in enabled wallet", async () => {
    vi.stubEnv("TICKET_EMAIL_SETUP_ENABLED", "1");
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|mail-owner" };
    const container = await renderWallet();
    expect(container.textContent).not.toContain(
      "Re-enable email imports after deletion"
    );
    expect(container.textContent).not.toContain("Enable future email imports");
    expect(mock.post).not.toHaveBeenCalled();
  });

  // the server reads and saves the codes, and the wallet shows the reported result
  it("imports a PDF's tickets in one request and reports how many were added", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|pdf-owner" };
    mock.parsePdf.mockResolvedValue(IMPORTED);
    const container = await renderWallet();
    mock.refreshUser.mockClear();
    await chooseFile(container);
    await settle();
    expect(mock.parsePdf).toHaveBeenCalledExactlyOnceWith(
      expect.any(File),
      "account-token"
    );
    // the account already holds the codes, so the wallet sends no edits of its own
    expect(mock.save).not.toHaveBeenCalled();
    expect(mock.refreshUser).toHaveBeenCalledExactlyOnceWith("account-token");
    expect(
      [...container.querySelectorAll("[data-code]")].map((ticket) =>
        ticket.getAttribute("data-code")
      )
    ).toEqual(expect.arrayContaining([FIRST, LINK]));
    expect(container.textContent).toContain(
      "Added 1 of 2 tickets from your PDF. The rest were already in your wallet."
    );
  });

  // a re-uploaded pdf reports what it found instead of an empty import
  it("says when every PDF ticket was already in the wallet", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|pdf-owner" };
    mock.parsePdf.mockResolvedValue({ ...IMPORTED, added: 0 });
    const container = await renderWallet();
    await chooseFile(container);
    await settle();
    expect(container.querySelectorAll("[data-code]")).toHaveLength(2);
    expect(container.textContent).toContain(
      "Found 2 tickets in your PDF, already in your wallet."
    );
    expect(container.textContent).not.toContain("Added 0");
  });

  // explain an incomplete read without hiding the tickets that were saved
  it("reports PDF codes that could not be read", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|pdf-owner" };
    mock.parsePdf.mockResolvedValue({
      ...IMPORTED,
      tickets: [FIRST],
      added: 1,
      partial: true,
    });
    const container = await renderWallet();
    await chooseFile(container);
    await settle();
    expect(container.querySelectorAll("[data-code]")).toHaveLength(1);
    expect(container.textContent).toContain("Added 1 ticket from your PDF");
    expect(container.textContent).toContain("couldn’t be read");
  });

  // a pdf without codes changes nothing and offers manual entry
  it("offers manual entry when the PDF has no codes", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|pdf-owner" };
    mock.parsePdf.mockResolvedValue({
      tickets: [],
      added: 0,
      pageCount: 1,
      partial: false,
    });
    const container = await renderWallet();
    mock.refreshUser.mockClear();
    await chooseFile(container);
    await settle();
    expect(mock.refreshUser).not.toHaveBeenCalled();
    expect(container.querySelectorAll("[data-code]")).toHaveLength(0);
    expect(container.textContent).not.toContain("from your PDF.");
    expect(container.textContent).toContain(
      "couldn't find a barcode or QR code in your PDF"
    );
  });

  // discard an old account's import result after a switch
  it("does not acknowledge another account's completed upload", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|pdf-owner" };
    let finish: (result: typeof IMPORTED) => void = () => undefined;
    mock.parsePdf.mockImplementationOnce(
      // hold the committed import response beyond the identity change
      () =>
        new Promise((resolve) => {
          finish = resolve;
        })
    );
    const container = await renderWallet();
    await chooseFile(container);
    expect(mock.parsePdf).toHaveBeenCalledOnce();
    mock.account.user = { user_id: "auth0|other-owner" };
    await act(async () => {
      root?.render(
        <Provider>
          <Tickets />
        </Provider>
      );
    });
    mock.refreshUser.mockClear();
    await act(async () => finish(IMPORTED));
    await settle();
    expect(container.textContent).not.toContain("from your PDF");
    expect(container.querySelectorAll("[data-code]")).toHaveLength(0);
    expect(mock.refreshUser).not.toHaveBeenCalled();
    expect(mock.save).not.toHaveBeenCalled();
  });

  // keep the upload transport private even when a test bypasses the route gate
  it("never sends a PDF without a current signed-in subject", async () => {
    const container = await renderWallet();
    await chooseFile(container);
    expect(mock.parsePdf).not.toHaveBeenCalled();
    expect(container.textContent).toContain("Sign in again");
  });

  // keep email-only copies scoped to the account while syncing real additions
  it("syncs new codes only and does not copy email ticket provenance to local storage", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = {
      user_id: "auth0|account",
      app_metadata: { emailImportedTickets: [FIRST] },
    };
    mock.account.tickets = [FIRST];
    const container = await renderWallet();
    await chooseImage(container);
    expect(container.querySelectorAll("[data-code]")).toHaveLength(2);
    expect(mock.save).toHaveBeenCalledExactlyOnceWith("account-token", {
      action: "add",
      code: SECOND,
      operationId: expect.any(String),
    });
    expect(localStorage.getItem("tickets")).not.toContain(FIRST);
  });

  // honor a removal selected while an account write is still in flight
  it("fences removals across a remount and cancels undispatched image edits", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|remount" };
    let releaseAdd: () => void = () => undefined;
    mock.save.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          releaseAdd = resolve;
        })
    );
    const original = await renderWallet();
    await chooseImage(original);
    expect(original.querySelectorAll("[data-code]")).toHaveLength(2);
    await act(async () => root?.unmount());
    const container = await renderWallet();
    // open the same device ticket before the old save has finished
    await act(async () => {
      container.querySelector<HTMLButtonElement>("[data-code]")?.click();
    });
    expect(container.querySelector("#delete-test-ticket")).not.toBeNull();
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>("#delete-test-ticket")
        ?.click();
    });
    expect(mock.save).toHaveBeenCalledTimes(1);
    await act(async () => releaseAdd());
    expect(
      mock.save.mock.calls.map(([, command]) => [command.action, command.code])
    ).toEqual([
      ["add", FIRST],
      ["remove", FIRST],
    ]);
    expect(container.querySelector("[data-code]")?.textContent).toBe(SECOND);
  });

  // use the browser image decoder without sending the image to the pdf endpoint
  it("keeps uploaded images on the existing barcode scan path", async () => {
    vi.stubGlobal(
      "createImageBitmap",
      vi.fn().mockResolvedValue({ close: vi.fn() })
    );
    vi.stubGlobal(
      "BarcodeDetector",
      class {
        // return a decoded qr code without an upstream lookup
        async detect() {
          return [{ format: "qr_code", rawValue: FIRST }];
        }
      }
    );
    const container = await renderWallet();
    await chooseFile(
      container,
      new File(["test bytes"], "ticket.png", { type: "image/png" })
    );
    // allow the lazy image scanner to finish before checking its wallet update
    await vi.waitFor(async () => {
      // flush delayed crop work before inspecting the committed wallet
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 10));
      });
      expect(container.querySelector("[data-code]")?.textContent).toBe(FIRST);
    });
    expect(container.querySelector("[data-code]")?.textContent).toBe(FIRST);
    expect(mock.parsePdf).not.toHaveBeenCalled();
    expect(mock.lookup).toHaveBeenCalledTimes(1);
  });

  // keep all image codes and their formats while avoiding account-only provenance copies
  it("adds multiple image tickets once and syncs qr encodings to the current account", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|multi-image" };
    vi.stubGlobal(
      "createImageBitmap",
      vi.fn().mockResolvedValue({ close: vi.fn() })
    );
    vi.stubGlobal(
      "BarcodeDetector",
      class {
        // enumerate all supported codes rather than one selected barcode
        async detect() {
          return [
            { rawValue: FIRST, format: "code_128" },
            { rawValue: SECOND, format: "qr_code" },
            { rawValue: FIRST, format: "code_128" },
          ];
        }
      }
    );
    const container = await renderWallet();
    await chooseFile(
      container,
      new File(["synthetic image"], "tickets.png", { type: "image/png" })
    );
    await vi.waitFor(async () => {
      // allow canvas yields and the resulting state updates to commit separately
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 10));
      });
      expect(container.querySelectorAll("[data-code]")).toHaveLength(2);
    });
    await chooseFile(
      container,
      new File(["synthetic image"], "tickets.png", { type: "image/png" })
    );
    await act(async () => {
      await Promise.resolve();
    });
    expect(container.querySelectorAll("[data-code]")).toHaveLength(2);
    expect(
      mock.save.mock.calls.slice(0, 2).map(([, command]) => command.code)
    ).toEqual([FIRST, `qr:${SECOND}`]);
    expect(mock.lookup).toHaveBeenCalled();
    expect(mock.parsePdf).not.toHaveBeenCalled();
  });

  // enrich saved rows rather than appending a second copy after an upload wins the race
  it("deduplicates an upload against delayed saved-ticket hydration", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|delayed-hydration" };
    mock.account.tickets = [FIRST];
    let finishLookup: (value: unknown) => void = () => undefined;
    mock.lookup.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishLookup = resolve;
        })
    );
    const container = await renderWallet();
    await chooseImage(container);
    expect(container.querySelectorAll("[data-code]")).toHaveLength(2);
    await act(async () => {
      finishLookup({
        id: FIRST,
        name: "Hydrated ticket",
        status: "Valid",
        usesRemaining: 2,
      });
      await Promise.resolve();
    });
    expect(container.querySelectorAll(`[data-code="${FIRST}"]`)).toHaveLength(
      1
    );
    expect(
      container
        .querySelector(`[data-code="${FIRST}"]`)
        ?.getAttribute("data-name")
    ).toBe("Hydrated ticket");
  });

  // stale account reads must not resurrect a ticket removed after immediate upload insertion
  it("does not recreate a removed upload when saved hydration resolves late", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|deleted-hydration" };
    mock.account.tickets = [FIRST];
    let finishLookup: (value: unknown) => void = () => undefined;
    mock.lookup.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishLookup = resolve;
        })
    );
    const container = await renderWallet();
    await chooseImage(container);
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>(`[data-code="${FIRST}"]`)
        ?.click();
    });
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>("#delete-test-ticket")
        ?.click();
    });
    await act(async () => {
      finishLookup({
        id: FIRST,
        name: "Stale ticket",
        status: "Valid",
        usesRemaining: 2,
      });
      await Promise.resolve();
    });
    expect(container.querySelector(`[data-code="${FIRST}"]`)).toBeNull();
    expect(container.querySelectorAll("[data-code]")).toHaveLength(1);
    expect(container.querySelector("[data-code]")?.textContent).toBe(SECOND);
  });

  // next and previous viewer controls follow the rendered wallet rather than upload order
  it("opens neighboring tickets in wallet order without re-acquiring wake locks", async () => {
    const container = await renderWallet();
    await chooseImage(container, [SECOND, FIRST]);
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>(`[data-code="${FIRST}"]`)
        ?.click();
    });
    expect(
      container
        .querySelector("[data-viewer-code]")
        ?.getAttribute("data-viewer-code")
    ).toBe(FIRST);
    expect(container.querySelector("#viewer-position")?.textContent).toBe(
      "1 of 2"
    );
    expect(
      container.querySelector<HTMLButtonElement>(
        '[aria-label="Previous ticket"]'
      )?.disabled
    ).toBe(true);
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>('[aria-label="Next ticket"]')
        ?.click();
    });
    expect(
      container
        .querySelector("[data-viewer-code]")
        ?.getAttribute("data-viewer-code")
    ).toBe(SECOND);
    expect(container.querySelector("#viewer-position")?.textContent).toBe(
      "2 of 2"
    );
    expect(
      container.querySelector<HTMLButtonElement>('[aria-label="Next ticket"]')
        ?.disabled
    ).toBe(true);
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>('[aria-label="Previous ticket"]')
        ?.click();
    });
    expect(
      container
        .querySelector("[data-viewer-code]")
        ?.getAttribute("data-viewer-code")
    ).toBe(FIRST);
    expect(KeepAwake.keepAwake).toHaveBeenCalledTimes(1);
    expect(mock.save).not.toHaveBeenCalled();
  });

  // a deep link changing during a pending removal starts a distinct viewer session
  it("keeps an auto-opened neighbor visible when the previous ticket deletion settles", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|pending-viewer" };
    mock.account.tickets = [FIRST, SECOND];
    const container = await renderWallet();
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>(`[data-code="${FIRST}"]`)
        ?.click();
    });
    let finishDelete: () => void = () => undefined;
    mock.save.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finishDelete = resolve;
        })
    );
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>("#delete-test-ticket")
        ?.click();
    });
    expect(mock.save).toHaveBeenCalledTimes(1);
    mock.query = { openTicket: SECOND };
    await act(async () => {
      root?.render(
        <Provider>
          <Tickets />
        </Provider>
      );
    });
    expect(
      container
        .querySelector("[data-viewer-code]")
        ?.getAttribute("data-viewer-code")
    ).toBe(SECOND);
    await act(async () => {
      finishDelete();
      await Promise.resolve();
    });
    expect(
      container
        .querySelector("[data-viewer-code]")
        ?.getAttribute("data-viewer-code")
    ).toBe(SECOND);
    expect(container.querySelector(`[data-code="${FIRST}"]`)).toBeNull();
    expect(KeepAwake.keepAwake).toHaveBeenCalledTimes(1);
  });

  // url opens use the same native lifetime as clicks and swipe changes
  it("acquires wake ownership for a query-opened ticket", async () => {
    const container = await renderWallet();
    await chooseImage(container);
    mock.query = { openTicket: SECOND };
    await act(async () => {
      root?.render(
        <Provider>
          <Tickets />
        </Provider>
      );
    });
    expect(
      container
        .querySelector("[data-viewer-code]")
        ?.getAttribute("data-viewer-code")
    ).toBe(SECOND);
    expect(KeepAwake.keepAwake).toHaveBeenCalledTimes(1);
  });

  // changing accounts must not leave a formerly owned email barcode in a swipe sequence
  it("closes an account-only viewer when its verified account leaves", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = {
      user_id: "auth0|swipe-owner",
      app_metadata: { emailImportedTickets: [FIRST, SECOND] },
    };
    mock.account.tickets = [FIRST, SECOND];
    const container = await renderWallet();
    await act(async () => {
      container
        .querySelector<HTMLButtonElement>(`[data-code="${FIRST}"]`)
        ?.click();
    });
    expect(container.querySelector("#viewer-position")?.textContent).toBe(
      "1 of 2"
    );
    mock.account.isAuthenticated = false;
    mock.account.user = null;
    mock.account.tickets = undefined;
    await act(async () => {
      root?.render(
        <Provider>
          <Tickets />
        </Provider>
      );
    });
    expect(container.querySelector("[data-viewer-code]")).toBeNull();
    expect(container.querySelectorAll("[data-code]")).toHaveLength(0);
    expect(KeepAwake.allowSleep).toHaveBeenCalled();
  });

  // present the supported alternative without accepting protected contents
  it("reports unsupported PDFs without saving tickets", async () => {
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|unsupported-pdf" };
    mock.parsePdf.mockRejectedValue(new ApiError(422, undefined));
    const container = await renderWallet();
    await chooseFile(container);
    expect(container.textContent).toContain("eligible PDF");
    expect(container.querySelectorAll("[data-code]")).toHaveLength(0);
    expect(mock.save).not.toHaveBeenCalled();
  });

  // android pickers use the first type, so a leading image type hides pdf files
  it("lists PDFs before photos in the upload picker", async () => {
    const container = await renderWallet();
    const input = container.querySelector<HTMLInputElement>(
      '[aria-label="Upload Image or PDF"]'
    );
    expect(input?.accept.split(",")).toEqual([
      "application/pdf",
      "image/*",
      ".pdf",
    ]);
  });

  // preserve the image-only picker when the release has no pdf capability
  it("does not advertise or dispatch PDF uploads while the parser is disabled", async () => {
    vi.stubEnv("TICKET_PDF_UPLOAD_ENABLED", "0");
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|disabled-pdf" };
    const container = await renderWallet();
    await chooseFile(container);
    expect(container.textContent).not.toContain(
      "upload a photo or eligible PDF"
    );
    expect(container.textContent).toContain("PDF upload is unavailable");
    expect(mock.parsePdf).not.toHaveBeenCalled();
  });

  // do not leave an already-open wallet stale as inbound receipts are claimed
  it("polls the visible authenticated wallet while email imports are enabled", async () => {
    vi.stubEnv("TICKET_EMAIL_SETUP_ENABLED", "1");
    vi.useFakeTimers();
    mock.account.isAuthenticated = true;
    mock.account.user = { user_id: "auth0|account" };
    mock.getAccessToken
      .mockResolvedValueOnce("original-token")
      .mockResolvedValueOnce("rotated-token");
    await renderWallet();
    expect(mock.refreshUser).toHaveBeenCalledExactlyOnceWith("original-token");
    await act(async () => vi.advanceTimersByTimeAsync(30_000));
    expect(mock.refreshUser).toHaveBeenCalledTimes(2);
    expect(mock.refreshUser).toHaveBeenLastCalledWith("rotated-token");
    await act(async () => root?.unmount());
    root = undefined;
    await act(async () => vi.advanceTimersByTimeAsync(30_000));
    expect(mock.refreshUser).toHaveBeenCalledTimes(2);
  });
});
