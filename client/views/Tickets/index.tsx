import {
  CapacitorBarcodeScanner,
  CapacitorBarcodeScannerAndroidScanningLibrary,
  CapacitorBarcodeScannerCameraDirection,
  CapacitorBarcodeScannerTypeHint,
} from "@capacitor/barcode-scanner";
import { KeepAwake } from "@capacitor-community/keep-awake";
import { ScreenBrightness } from "@capacitor-community/screen-brightness";
import type { IScannerControls } from "@zxing/browser";
import type { BarcodeFormat, DecodeHintType } from "@zxing/library";
import clsx from "clsx";
import { useAtom } from "jotai";
import { DateTime } from "luxon";
import React, {
  ReactElement,
  Suspense,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import type {
  ReservationAccount,
  Ticket as TicketType,
  TicketCodeFormat,
  TicketPdfResult,
  TicketStorage,
  TicketWalletCommand,
} from "shared/contracts/tickets";
import { sortBy } from "shared/lib/arrays";
import { getSeoMetadata } from "shared/lib/seo";
import { getSavedTicketCode, parseSavedTicketCode } from "shared/lib/tickets";

import { AppTeaser } from "~/components/AppTeaser";
import { ErrorBoundary } from "~/components/ErrorBoundary";
import { Page } from "~/components/Page";
import { SeoHelmet } from "~/components/SeoHelmet";
import { Skeleton, SkeletonGroup } from "~/components/Skeleton";
import { TicketEmailDevErase } from "~/components/TicketEmailDevErase";
import { TicketEmailResume } from "~/components/TicketEmailResume";
import {
  ApiError,
  get,
  post,
  postTicketPdf,
  postTicketWalletCommand,
} from "~/lib/api";
import { useQuery } from "~/lib/browser";
import { useDevice } from "~/lib/device";
import { useFavoriteRoutes } from "~/lib/favoriteRoutes";
import { getNearbyTicketGroups } from "~/lib/nearbyTickets";
import { useTerminals } from "~/lib/terminals";
import { useUser } from "~/lib/user";
import ScanIcon from "~/static/images/icons/solid/barcode-scan.svg";
import ErrorIcon from "~/static/images/icons/solid/exclamation-triangle.svg";
import ManualIcon from "~/static/images/icons/solid/keyboard.svg";
import SpinnerIcon from "~/static/images/icons/solid/spinner-third.svg";
import SyncIcon from "~/static/images/icons/solid/sync-alt.svg";
import StopIcon from "~/static/images/icons/solid/times.svg";

import { TicketsPublicContent } from "../TicketsPublicContent";
const BarcodeOverlay = React.lazy(() =>
  import("./BarcodeOverlay").then(({ BarcodeOverlay }) => ({
    default: BarcodeOverlay,
  }))
);
import { commitTicketRemoval } from "./deletion";
import { scanTicketImage } from "./imageScan";
import { LoginPrompt } from "./LoginPrompt";
import { getTicketNavigation } from "./navigation";
import {
  mergeEmailImportedTickets,
  normalizeTicketList,
  removeStoredTicket,
  ticketsAtom,
} from "./storage";
import { Ticket } from "./Ticket";
import { TicketUploadIcon } from "./TicketUploadIcon";
import { createTicketViewerEffects } from "./viewerEffects";

interface WebBarcodeScanner {
  BarcodeFormat: typeof import("@zxing/library").BarcodeFormat;
  BrowserCodeReader: typeof import("@zxing/browser").BrowserCodeReader;
  BrowserMultiFormatReader: typeof import("@zxing/browser").BrowserMultiFormatReader;
  DecodeHintType: typeof import("@zxing/library").DecodeHintType;
}

interface ImageBarcodeScanner extends WebBarcodeScanner {
  decodeQr: typeof import("jsqr").default;
}

let webBarcodeScannerPromise: Promise<WebBarcodeScanner> | undefined;
let imageBarcodeScannerPromise: Promise<ImageBarcodeScanner> | undefined;

const loadWebBarcodeScanner = (): Promise<WebBarcodeScanner> => {
  if (!webBarcodeScannerPromise) {
    webBarcodeScannerPromise = Promise.all([
      import("@zxing/browser"),
      import("@zxing/library"),
    ]).then(([browser, library]) => ({
      BarcodeFormat: library.BarcodeFormat,
      BrowserCodeReader: browser.BrowserCodeReader,
      BrowserMultiFormatReader: browser.BrowserMultiFormatReader,
      DecodeHintType: library.DecodeHintType,
    }));
    webBarcodeScannerPromise.catch(() => {
      webBarcodeScannerPromise = undefined;
    });
  }
  return webBarcodeScannerPromise;
};

const loadImageBarcodeScanner = (): Promise<ImageBarcodeScanner> => {
  if (!imageBarcodeScannerPromise) {
    imageBarcodeScannerPromise = Promise.all([
      loadWebBarcodeScanner(),
      import("jsqr"),
    ]).then(([scanner, { default: decodeQr }]) => ({ ...scanner, decodeQr }));
    imageBarcodeScannerPromise.catch(() => {
      imageBarcodeScannerPromise = undefined;
    });
  }
  return imageBarcodeScannerPromise;
};

const getWebScannerHints = ({
  BarcodeFormat,
  DecodeHintType,
}: WebBarcodeScanner): Map<DecodeHintType, BarcodeFormat[]> =>
  new Map([
    [
      DecodeHintType.POSSIBLE_FORMATS,
      [BarcodeFormat.CODE_128, BarcodeFormat.QR_CODE],
    ],
  ]);

interface TicketCodeScan {
  code: string;
  codeFormat: TicketCodeFormat;
}

// keep wallet actions readable without a colored wrapper
const HEADER_ACTION_CLASSES = clsx(
  "group flex min-h-16 cursor-pointer flex-col items-center justify-center gap-1 rounded-xl border px-2 py-2 text-center transition",
  "sm:flex-row sm:justify-start sm:gap-3 sm:px-3 sm:text-left",
  "border-black/10 bg-white text-gray-900 hover:-translate-y-0.5 hover:bg-green-dark/5 hover:shadow-lg dark:border-white/20 dark:bg-white/5 dark:text-gray-100 dark:hover:bg-white/10"
);

// retain recognizable icons on light and dark surfaces
const HEADER_ACTION_ICON_CLASSES = clsx(
  "flex h-9 shrink-0 items-center justify-center rounded-xl text-lg transition sm:h-10 sm:text-xl",
  "bg-green-dark/10 text-green-dark dark:bg-white/10 dark:text-green-light"
);

// keep known ticket copy visible while device tools and saved tickets resolve
const TicketsLoadingState = (): ReactElement => (
  <Page publicTitle="Tickets">
    <TicketsPublicContent
      tools={
        <SkeletonGroup
          className="grid grid-cols-3 gap-2"
          label="Loading ticket tools"
        >
          <Skeleton className="h-[94px] sm:h-16" />
          <Skeleton className="h-[94px] sm:h-16" />
          <Skeleton className="h-[94px] sm:h-16" />
        </SkeletonGroup>
      }
    />
    <SkeletonGroup className="mt-5 space-y-3" label="Loading saved tickets">
      {/* reserve only unresolved ticket rows */}
      {[0, 1].map((index) => (
        <section
          className="rounded-2xl border border-[rgba(0,0,0,0.08)] bg-white p-4 shadow-sm dark:border-[rgba(255,255,255,0.08)] dark:bg-[#00202a]"
          key={index}
        >
          <Skeleton className="h-5 w-2/5" variant="text" />
          <Skeleton className="mt-3 h-4 w-3/5" variant="text" />
        </section>
      ))}
    </SkeletonGroup>
  </Page>
);

const TicketOverlayLoadingState = (): ReactElement => (
  <div className="fixed inset-0 z-20 flex items-center justify-center bg-[rgba(0,20,26,0.86)] px-4 py-8 backdrop-blur-md">
    <SkeletonGroup
      className="w-full max-w-lg overflow-hidden rounded-3xl bg-white shadow-2xl dark:bg-[#00202a]"
      label="Loading ticket"
    >
      <div className="space-y-3 bg-green-dark p-5">
        <Skeleton className="h-5 w-24 bg-white/20" variant="text" />
        <Skeleton className="h-8 w-3/5 bg-white/20" variant="text" />
      </div>
      <div className="space-y-5 p-5">
        <Skeleton className="mx-auto h-56 w-full max-w-xs" />
        <Skeleton className="mx-auto h-4 w-3/4" variant="text" />
        <div className="grid grid-cols-2 gap-3">
          <Skeleton className="h-11" />
          <Skeleton className="h-11" />
        </div>
      </div>
    </SkeletonGroup>
  </div>
);
// ZXing result format
const getTicketCodeFormatFromZxing = (
  format: BarcodeFormat | undefined,
  qrCodeFormat: BarcodeFormat
): TicketCodeFormat => {
  // QR ZXing format
  if (format === qrCodeFormat) {
    return "qr";
  }

  return "barcode";
};

// native result format
const getTicketCodeFormatFromNative = (
  format?: CapacitorBarcodeScannerTypeHint
): TicketCodeFormat => {
  // QR native format
  if (format === CapacitorBarcodeScannerTypeHint.QR_CODE) {
    return "qr";
  }

  return "barcode";
};

// ticket lookup path
const getTicketLookupPath = (code: string): string => {
  return `/tickets/${encodeURIComponent(code)}`;
};

// recognize pdfs when a file picker leaves the media type empty
const isTicketPdf = (file: File): boolean =>
  file.type === "application/pdf" || /\.pdf$/iu.test(file.name);

// preserve native brightness and wake ownership across route remounts without starting effects on import
const nativeViewerEffects = createTicketViewerEffects({
  getBrightness: () => ScreenBrightness.getBrightness(),
  setBrightness: (brightness) => ScreenBrightness.setBrightness({ brightness }),
  keepAwake: () => KeepAwake.keepAwake(),
  allowSleep: () => KeepAwake.allowSleep(),
});

// retain outstanding account writes through ticket page remounts
const uploadSaves = new Map<string, Promise<boolean>>();

// keep pending saves scoped to the account and the specific code
const uploadSaveKey = (subject: string, code: string): string =>
  JSON.stringify([subject, code]);

// pluralize a ticket count for wallet status messages
const ticketCount = (count: number): string =>
  `${count} ${count === 1 ? "ticket" : "tickets"}`;

// distinguish newly saved pdf tickets from ones the wallet already held
const getPdfImportMessage = (found: number, added: number): string => {
  // every code was already saved, so nothing was missed
  if (!added) {
    return `Found ${ticketCount(found)} in your PDF, already in your wallet.`;
  }
  // report the overlap when only some codes were new
  if (added < found) {
    return `Added ${added} of ${ticketCount(found)} from your PDF. The rest were already in your wallet.`;
  }
  return `Added ${ticketCount(added)} from your PDF.`;
};

// map pdf import errors to actionable messages
const getTicketPdfError = (error: unknown): string => {
  const status = error instanceof ApiError ? error.status : undefined;
  switch (status) {
    case 400:
    case 415:
    case 422:
      return "We couldn’t read tickets from that PDF. Use an eligible PDF with no more than 12 pages.";
    case 401:
      return "Sign in again before uploading a ticket PDF.";
    case 413:
      return "This PDF is too large. Upload a PDF under 20 MB.";
    case 429:
      return "Too many ticket uploads. Wait a moment and try again.";
    default:
      return "PDF upload is unavailable right now. Try again later.";
  }
};

// account-first sorting
const sortTickets = (
  tickets: Array<TicketStorage | ReservationAccount>
): Array<TicketStorage | ReservationAccount> => {
  return sortBy(tickets, "id").sort((firstTicket, secondTicket) => {
    // account ordering guard
    if (firstTicket.type === secondTicket.type) {
      return 0;
    }

    return firstTicket.type === "reservation" ? -1 : 1;
  });
};

// preferred camera
const getPreferredCameraId = (
  cameras: MediaDeviceInfo[]
): string | undefined => {
  const rearCamera = cameras.find(({ label }) =>
    /back|trás|rear|traseira|environment|ambiente/gi.test(label)
  );

  return (rearCamera || cameras[cameras.length - 1])?.deviceId;
};

// WSF expiration boundary
const getTicketExpirationBoundary = (): DateTime =>
  DateTime.local()
    .set({
      hour: 3,
      minute: 0,
      second: 0,
      millisecond: 0,
    })
    .plus({ day: 1 });

// unusable ticket grouping
const isInvalidTicket = (
  ticket: TicketStorage | ReservationAccount
): boolean => {
  // reservation accounts stay active
  if (ticket.type !== "ticket") {
    return false;
  }

  const { expirationDate, usesRemaining } = ticket;

  // pending lookups stay active
  if (typeof usesRemaining !== "number") {
    return false;
  }

  // upstream invalid status
  if (ticket.status !== "Valid") {
    return true;
  }

  // expired pass
  if (
    typeof expirationDate === "number" &&
    DateTime.fromMillis(expirationDate) < getTicketExpirationBoundary()
  ) {
    return true;
  }

  return usesRemaining === 0;
};

// render the enhanced ticket wallet
export const Tickets = (): ReactElement => {
  const [selectedCameraId, setSelectedCameraId] = useState<string | undefined>(
    undefined
  );
  const [controls, setControls] = useState<IScannerControls | null>(null);
  const [cameras, setCameras] = useState<MediaDeviceInfo[]>([]);
  const previewRef = useRef<HTMLVideoElement | null>(null);
  const [localTickets, setTickets] = useAtom(ticketsAtom);
  const [walletError, setWalletError] = useState<string | null>(null);
  const [ticketNumber, setTicketNumber] = useState<string>("");
  const [isScanning, setScanning] = useState<boolean>(false);
  const [isAdding, setAdding] = useState<boolean>(false);
  const [isManualEntry, setManualEntry] = useState<boolean>(false);
  const [cameraError, setCameraError] = useState<string | null>(null);
  const [uploadError, setUploadError] = useState<string | null>(null);
  const [importedPdf, setImportedPdf] = useState<{
    scope: symbol;
    found: number;
    added: number;
  }>();
  const removedTicketVersions = useRef(new Map<string, number>());
  const hydratingTickets = useRef(
    new Map<string, { scope: symbol; version: number }>()
  );
  const [isUploading, setUploading] = useState(false);
  const [expanded, setExpanded] = useState<
    TicketStorage | ReservationAccount | null
  >(null);
  const [showInvalidTickets, setShowInvalidTickets] = useState<boolean>(false);
  const autoOpenedTicketId = useRef<string | null>(null);
  const viewerSession = useRef(0);
  const viewerArrival = useRef<
    { scope: symbol; direction: "previous" | "next" } | undefined
  >(undefined);
  const navigationFocus = useRef<"previous" | "next" | undefined>(undefined);
  const {
    add: codeInput,
    format: codeFormatInput,
    nearbyTerminal: nearbyTerminalId,
    openTicket: openTicketId,
  } = useQuery();
  const device = useDevice();
  const { terminals } = useTerminals();
  const [favoriteRouteIds] = useFavoriteRoutes();
  const [
    { isAuthenticated, user, tickets: savedTickets },
    { getAccessToken, refreshUser },
  ] = useUser();
  const accountSubject = isAuthenticated ? user?.user_id : undefined;
  const importedCodes = accountSubject
    ? user?.app_metadata?.emailImportedTickets
    : undefined;
  const activeWallet = useRef({
    accountSubject,
    savedTickets,
    importedCodes,
    localTickets,
    scope: Symbol(),
  });
  activeWallet.current = {
    accountSubject,
    savedTickets,
    importedCodes,
    localTickets,
    scope:
      activeWallet.current.accountSubject === accountSubject
        ? activeWallet.current.scope
        : Symbol(),
  };
  const walletActions = useRef({ getAccessToken, refreshUser });
  walletActions.current = { getAccessToken, refreshUser };
  const pdfUploadEnabled = process.env.TICKET_PDF_UPLOAD_ENABLED === "1";
  // combine the account-only stubs with the existing device wallet
  const tickets = useMemo(
    () => mergeEmailImportedTickets(localTickets, savedTickets, importedCodes),
    [localTickets, savedTickets, importedCodes]
  );
  const openedImportSubject = useRef<string | undefined>(undefined);
  const selectedStillOwned = Boolean(
    expanded &&
    tickets.some(
      (ticket) => ticket.type === expanded.type && ticket.id === expanded.id
    )
  );
  const visibleExpanded =
    selectedStillOwned &&
    (!openedImportSubject.current ||
      (openedImportSubject.current === accountSubject &&
        Boolean(expanded && importedCodes?.includes(expanded.id))))
      ? expanded
      : null;

  // close stale private viewers when their ticket or owning account leaves the current wallet
  useEffect(() => {
    if (expanded && !visibleExpanded) {
      viewerSession.current += 1;
      navigationFocus.current = undefined;
      viewerArrival.current = undefined;
      openedImportSubject.current = undefined;
      setExpanded(null);
    }
  }, [expanded, visibleExpanded]);
  const viewerIsOpen = Boolean(device && visibleExpanded);
  const useViewerBrightness = Boolean(
    device?.isNativeMobile ||
    device?.operatingSystem === "android" ||
    device?.operatingSystem === "ios"
  );
  // auto-open and manual-open share native custody while swipes keep the same acquisition
  useEffect(() => {
    if (!viewerIsOpen) {
      return;
    }
    const lease = nativeViewerEffects.acquire(useViewerBrightness);
    lease.ready.catch(() => undefined);
    // release after in-flight native operations on close, account disappearance or unmount
    return () => {
      lease.release().catch(() => undefined);
    };
  }, [viewerIsOpen, useViewerBrightness]);

  // send the requested edit without overwriting simultaneous additions
  const editSavedTicket = async (
    action: TicketWalletCommand["action"],
    code: string
  ): Promise<void> => {
    const token = await getAccessToken();
    // do not send signed-out or unresolved edits
    if (!token) {
      throw new Error("Sign in again to update your saved tickets.");
    }
    await postTicketWalletCommand(token, {
      action,
      code,
      operationId: globalThis.crypto.randomUUID(),
    });
    // a committed edit remains successful if the refresh cannot finish
    await refreshUser(token).catch(() => undefined);
  };

  // reopen only the authenticated current verified email after explicit consent
  const resumeEmailImports = async (): Promise<void> => {
    const token = await getAccessToken();
    // require current account authorization for the native action
    if (!token) {
      throw new Error("Sign in before enabling email imports.");
    }
    await post<void>("/user/tickets/email/enable", {}, token);
  };

  // erase only retained mail belonging to the account that requested this action
  const eraseDevelopmentMail = async (): Promise<void> => {
    const subject = accountSubject;
    const { scope } = activeWallet.current;
    const token = await getAccessToken();
    // never carry a delayed destructive action into another signed-in identity
    if (
      !token ||
      !subject ||
      activeWallet.current.accountSubject !== subject ||
      activeWallet.current.scope !== scope
    ) {
      throw new Error(
        "Sign in with your verified email before erasing retained mail."
      );
    }
    await post<void>("/user/tickets/email/erase", {}, token);
  };

  // cancel undispatched upload commands when the wallet unmounts
  useEffect(() => {
    // invalidate only this mount's queued work
    return () => {
      activeWallet.current.scope = Symbol();
    };
  }, []);

  // refresh signed-in wallets while the visible ticket page is open
  useEffect(() => {
    // do not start interactive sign-in from an anonymous ticket page
    if (!accountSubject) {
      return;
    }
    let refreshing = false;
    let active = true;
    // avoid overlapping reads and background refreshes
    const syncWallet = (): void => {
      // fetch only for the current foreground wallet
      if (refreshing || document.visibilityState === "hidden") {
        return;
      }
      refreshing = true;
      walletActions.current
        .getAccessToken()
        .then(async (token) => {
          // never refresh a departed account or fall back to a stale token
          if (
            active &&
            token &&
            activeWallet.current.accountSubject === accountSubject
          ) {
            await walletActions.current.refreshUser(token);
          }
        })
        .catch(() => undefined)
        .finally(() => {
          refreshing = false;
        });
    };
    syncWallet();
    window.addEventListener("focus", syncWallet);
    const interval =
      process.env.TICKET_EMAIL_SETUP_ENABLED === "1"
        ? window.setInterval(syncWallet, 30_000)
        : undefined;
    // stop polling this identity when its wallet is no longer mounted
    return () => {
      active = false;
      window.removeEventListener("focus", syncWallet);
      window.clearInterval(interval);
    };
  }, [accountSubject]);

  const getTicketAccessToken = async (): Promise<string | undefined> => {
    try {
      return await getAccessToken();
    } catch {
      return undefined;
    }
  };

  // bind detail reads to the wallet that requested them before awaiting a token
  const getTicket = async (ticketId: string): Promise<TicketType> => {
    const { scope } = activeWallet.current;
    const accessToken = await getTicketAccessToken();
    // do not send a previous wallet's ticket identifier with a new account token
    if (activeWallet.current.scope !== scope) {
      throw new Error("Ticket lookup cancelled after account change");
    }
    return await get<TicketType>(getTicketLookupPath(ticketId), accessToken);
  };

  // add saved tickets from cloud
  useEffect(() => {
    savedTickets?.forEach((savedCode) => {
      // receipt tickets stay account-scoped and never enter device storage
      if (importedCodes?.includes(savedCode)) {
        return;
      }
      const ticketCode = parseSavedTicketCode(savedCode);
      addCode(ticketCode.code, {
        codeFormat: ticketCode.codeFormat,
        fromSaved: true,
      });
    });
  }, [savedTickets, importedCodes]);

  // enrich existing tickets only while their requesting wallet and removal generation remain live
  const refreshTicket = async (ticket: TicketStorage): Promise<void> => {
    const { scope } = activeWallet.current;
    const version = removedTicketVersions.current.get(ticket.id) ?? 0;
    const data = await getTicket(ticket.id);
    // a delayed detail result must never recreate a removed ticket or cross accounts
    if (
      activeWallet.current.scope !== scope ||
      (removedTicketVersions.current.get(ticket.id) ?? 0) !== version
    ) {
      return;
    }
    setTickets((current) =>
      current.map((currentTicket) =>
        currentTicket.type === "ticket" && currentTicket.id === ticket.id
          ? {
              ...currentTicket,
              ...data,
              codeFormat: currentTicket.codeFormat,
              id: currentTicket.id,
              sourceUpdatedAt: data.sourceUpdatedAt ?? null,
              type: "ticket" as const,
            }
          : currentTicket
      )
    );
    setExpanded((current) =>
      current && current.type === "ticket" && current.id === ticket.id
        ? {
            ...current,
            ...data,
            codeFormat: current.codeFormat,
            id: current.id,
            sourceUpdatedAt: data.sourceUpdatedAt ?? null,
            type: "ticket",
          }
        : current
    );
  };

  const stopScanning = (inputControls = controls) => {
    // active controls
    if (inputControls) {
      inputControls.stop();
      setControls(null);
    }
    setCameraError(null);
    setTicketNumber("");
    setScanning(false);
  };

  useEffect(() => {
    if (codeInput) {
      addCode(decodeURIComponent(codeInput), {
        codeFormat: codeFormatInput === "qr" ? "qr" : "barcode",
      });
    }

    return () => {
      stopScanning(controls);
    };
  }, []);

  // prevent duplicate accounts
  useEffect(() => {
    const normalizedTickets = normalizeTicketList(localTickets);

    // duplicate account cleanup
    if (
      normalizedTickets.length !== localTickets.length ||
      normalizedTickets.some((ticket, index) => ticket !== localTickets[index])
    ) {
      setTickets(normalizedTickets);
    }
  }, [setTickets, localTickets]);

  useEffect(() => {
    if (
      !device ||
      !openTicketId ||
      autoOpenedTicketId.current === openTicketId
    ) {
      return;
    }
    const ticket = tickets.find((ticket) => ticket.id === openTicketId);
    if (ticket) {
      autoOpenedTicketId.current = openTicketId;
      viewerArrival.current = undefined;
      viewerSession.current += 1;
      navigationFocus.current = undefined;
      openedImportSubject.current = importedCodes?.includes(ticket.id)
        ? accountSubject
        : undefined;
      setExpanded(ticket);
    }
  }, [device, openTicketId, tickets, importedCodes, accountSubject]);

  if (!device) {
    return <TicketsLoadingState />;
  }

  // select a neighboring code without changing the native brightness or wake lock owner
  const selectOverlayTicket = (
    ticket: TicketStorage | ReservationAccount
  ): void => {
    viewerSession.current += 1;
    openedImportSubject.current = importedCodes?.includes(ticket.id)
      ? accountSubject
      : undefined;
    setExpanded(ticket);
  };

  // show an explicitly selected code without carrying keyboard focus from a previous viewer
  const openOverlay = (ticket: TicketStorage | ReservationAccount): void => {
    viewerArrival.current = undefined;
    navigationFocus.current = undefined;
    selectOverlayTicket(ticket);
  };

  // clear the private code immediately and let the visibility owner release native effects
  const closeOverlay = (): Promise<void> => {
    viewerArrival.current = undefined;
    viewerSession.current += 1;
    navigationFocus.current = undefined;
    openedImportSubject.current = undefined;
    setExpanded(null);
    return Promise.resolve();
  };

  // persist and remove saved ticket
  const removeTicket = async (
    deleted: TicketStorage | ReservationAccount
  ): Promise<void> => {
    const key = accountSubject
      ? uploadSaveKey(accountSubject, deleted.id)
      : undefined;
    const pending = key ? uploadSaves.get(key) : undefined;
    const { scope } = activeWallet.current;
    const session = viewerSession.current;
    // remove local ticket
    const removeLocal = (): void => {
      // an old account's completion cannot mutate a newly selected wallet
      if (activeWallet.current.scope !== scope) {
        return;
      }
      removedTicketVersions.current.set(
        deleted.id,
        (removedTicketVersions.current.get(deleted.id) ?? 0) + 1
      );
      // clear only the observed upload save
      if (key && uploadSaves.get(key) === pending) {
        uploadSaves.delete(key);
      }
      setTickets((current) => removeStoredTicket(current, deleted));
    };

    const savedCode = savedTickets?.find(
      (code) => parseSavedTicketCode(code).code === deleted.id
    );
    // order removal behind any upload save still racing the account refresh
    const removeSaved = async (): Promise<void> => {
      const attempted = await pending;
      // do not apply a delayed removal to a newly signed-in account
      if (activeWallet.current.scope !== scope) {
        throw new Error("Your account changed. Open the ticket and try again.");
      }
      // remove an attempted write even if the response was lost
      if (savedCode !== undefined || attempted) {
        await editSavedTicket(
          "remove",
          savedCode ??
            getSavedTicketCode(deleted.id, deleted.codeFormat ?? "barcode")
        );
      }
    };
    await commitTicketRemoval({
      // a late deletion must not close a different ticket opened after confirmation
      closeOverlay: async () => {
        if (
          viewerSession.current === session &&
          activeWallet.current.scope === scope
        ) {
          await closeOverlay();
        }
      },
      removeLocal,
      removeSaved: savedCode !== undefined || pending ? removeSaved : undefined,
    });
  };

  // retry device-only additions without rebuilding the account list
  const syncAddedTicket = async (
    code: string,
    codeFormat: TicketCodeFormat
  ): Promise<void> => {
    // avoid resending a code already in the account
    if (
      !isAuthenticated ||
      savedTickets?.some(
        (savedCode) => parseSavedTicketCode(savedCode).code === code
      )
    ) {
      return;
    }
    setWalletError(null);
    try {
      await editSavedTicket("add", getSavedTicketCode(code, codeFormat));
    } catch (error) {
      setWalletError(
        error instanceof ApiError && error.status === 409
          ? "Your saved tickets changed. Refresh the wallet and try again."
          : "Couldn’t sync this ticket. Try adding the code again when you’re online."
      );
    }
  };

  // add a single entered code without allowing delayed lookups to duplicate uploaded tickets
  async function addCode(
    code: string,
    options: { codeFormat?: TicketCodeFormat; fromSaved?: boolean } = {}
  ): Promise<void> {
    const codeFormat = options.codeFormat ?? "barcode";
    const addedAt = Date.now();
    const { scope } = activeWallet.current;
    const version = removedTicketVersions.current.get(code) ?? 0;
    // require both identity and removal ownership after every asynchronous lookup
    const currentRequest = (): boolean =>
      activeWallet.current.scope === scope &&
      (removedTicketVersions.current.get(code) ?? 0) === version;
    // retry account sync without duplicating an existing device or imported code
    if (tickets.some(({ id }) => id === code)) {
      if (!options.fromSaved) {
        await syncAddedTicket(code, codeFormat);
      }
      return;
    }
    // preserve the existing single reservation account constraint
    if (code.startsWith("R")) {
      // do not save a second reservation account that the wallet cannot display
      if (
        activeWallet.current.localTickets.some(
          (ticket) => ticket.type === "reservation" && ticket.id !== code
        )
      ) {
        return;
      }
      setTickets((current) =>
        current.some((ticket) => ticket.type === "reservation")
          ? current
          : [...current, { type: "reservation", id: code, codeFormat }]
      );
    } else {
      // reserve saved account codes before lookup so late results can only enrich a live row
      if (options.fromSaved) {
        setTickets((current) =>
          current.some((ticket) => ticket.id === code)
            ? current
            : [...current, { type: "ticket", id: code, codeFormat, addedAt }]
        );
      }
      setAdding(true);
      try {
        const data = await getTicket(code);
        // deletion or account change cancels this particular hydration attempt
        if (!currentRequest()) {
          return;
        }
        setTickets((current) => {
          const present = current.some((ticket) => ticket.id === code);
          // saved hydration enriches only its reserved row rather than appending stale snapshots
          if (present) {
            return current.map((ticket) =>
              ticket.id === code && ticket.type === "ticket"
                ? {
                    ...ticket,
                    ...data,
                    id: code,
                    type: "ticket",
                    codeFormat: ticket.codeFormat,
                  }
                : ticket
            );
          }
          return options.fromSaved
            ? current
            : [
                ...current,
                { ...data, type: "ticket", id: code, codeFormat, addedAt },
              ];
        });
      } catch {
        // keep qr codes available offline without replacing an existing uploaded ticket
        if (!options.fromSaved && codeFormat === "qr" && currentRequest()) {
          setTickets((current) =>
            current.some((ticket) => ticket.id === code)
              ? current
              : [...current, { type: "ticket", id: code, codeFormat, addedAt }]
          );
        }
      } finally {
        // do not mutate a newly selected wallet's loading state
        if (activeWallet.current.scope === scope) {
          setAdding(false);
        }
      }
    }
    // saved hydration is a read and never sends a wallet command
    if (!options.fromSaved && currentRequest()) {
      await syncAddedTicket(code, codeFormat);
    }
  }

  // hydrate uploaded image details two at a time without delaying their visible ticket stubs
  const hydrateImageTickets = async (
    scans: TicketCodeScan[],
    scope: symbol
  ): Promise<void> => {
    const codes = scans
      .filter(({ code }) => !code.startsWith("R"))
      .slice(0, 50)
      .map((scan) => ({
        ...scan,
        version: removedTicketVersions.current.get(scan.code) ?? 0,
      }));
    let next = 0;
    // keep each worker inside the wallet which selected the uploaded image
    const worker = async (): Promise<void> => {
      while (next < codes.length && activeWallet.current.scope === scope) {
        const { code, codeFormat, version } = codes[next++];
        const pending = hydratingTickets.current.get(code);
        // never start queued reads for a ticket removed since this upload
        if ((removedTicketVersions.current.get(code) ?? 0) !== version) {
          continue;
        }
        // share reads only within the same account and removal generation
        if (pending?.scope === scope && pending.version === version) {
          continue;
        }
        const job = { scope, version };
        hydratingTickets.current.set(code, job);
        try {
          await refreshTicket({ type: "ticket", id: code, codeFormat });
        } catch {
          // unavailable details never discard a decoded image ticket
        } finally {
          // an old wallet must not clear a new wallet's hydration marker
          if (hydratingTickets.current.get(code) === job) {
            hydratingTickets.current.delete(code);
          }
        }
      }
    };
    await Promise.all([worker(), worker()]);
  };

  // serialize uploaded wallet writes and refresh the account only once per batch
  const syncUploadedTickets = async (
    subject: string,
    scans: TicketCodeScan[]
  ): Promise<void> => {
    const known = new Set(
      activeWallet.current.savedTickets?.map(
        (saved) => parseSavedTicketCode(saved).code
      )
    );
    const additions = scans.filter(({ code }) => !known.has(code));
    // leave account-owned codes untouched
    if (!additions.length) {
      return;
    }
    const { scope } = activeWallet.current;
    setWalletError(null);
    const tokenPromise = getAccessToken().catch(() => undefined);
    let tail = Promise.resolve(false);
    let failed = false;
    // submit one queued edit only to its originating account
    const save = async (scan: TicketCodeScan): Promise<boolean> => {
      const token = await tokenPromise;
      // never send queued writes into a different session
      if (activeWallet.current.scope !== scope) {
        return false;
      }
      // retain a local copy when account sync is unavailable
      if (!token) {
        failed = true;
        return false;
      }
      try {
        await postTicketWalletCommand(token, {
          action: "add",
          code: getSavedTicketCode(scan.code, scan.codeFormat),
          operationId: globalThis.crypto.randomUUID(),
        });
      } catch {
        failed = true;
      }
      return true;
    };
    // queue every removal barrier before displaying the local copies
    for (const scan of additions) {
      const key = uploadSaveKey(subject, scan.code);
      const previous = uploadSaves.get(key);
      // order the edit behind prior writes even if a previous wallet unmounted
      tail = Promise.all([tail, previous]).then(async ([, attempted]) => {
        const next = await save(scan);
        return Boolean(attempted || next);
      });
      const observed = tail;
      uploadSaves.set(key, observed);
      // forget canceled writes that never reached the account
      observed.then((attempted) => {
        // retain only the latest active account fence
        if (!attempted && uploadSaves.get(key) === observed) {
          uploadSaves.delete(key);
        }
      });
    }
    await tail;
    // ignore delayed results for a departed account
    if (activeWallet.current.scope !== scope) {
      return;
    }
    const token = await tokenPromise;
    await (token ? refreshUser(token).catch(() => undefined) : undefined);
    // keep the local tickets and offer a retry after failed cloud writes
    if (failed && activeWallet.current.scope === scope) {
      setWalletError(
        "Some image tickets couldn’t sync. Upload the image again to retry saving them to your account."
      );
    }
  };

  // show decoded codes in this wallet through the existing reservation and removal fences
  const mergeDecodedTickets = (scans: TicketCodeScan[]): TicketCodeScan[] => {
    const { current } = activeWallet;
    const existingReservation =
      current.localTickets.find((ticket) => ticket.type === "reservation")
        ?.id ??
      current.savedTickets
        ?.map((saved) => parseSavedTicketCode(saved).code)
        .find((code) => code.startsWith("R"));
    let reservation = existingReservation;
    const unique = new Map<string, TicketCodeScan>();
    // retain one reservation account while preserving all ordinary ticket codes
    for (const scan of scans) {
      // preserve the wallet's existing single reservation account rule
      if (scan.code.startsWith("R")) {
        if (reservation && reservation !== scan.code) {
          continue;
        }
        reservation = scan.code;
      }
      unique.set(scan.code, scan);
    }
    const accepted = [...unique.values()];
    const accountOnlyCodes = new Set(current.importedCodes);
    const addedAt = Date.now();
    // merge against the latest device state without copying private email imports locally
    setTickets((storedTickets) => {
      const stored = new Set(storedTickets.map((ticket) => ticket.id));
      const additions: Array<TicketStorage | ReservationAccount> = accepted
        .filter(({ code }) => !stored.has(code) && !accountOnlyCodes.has(code))
        .map(({ code, codeFormat }) =>
          code.startsWith("R")
            ? { type: "reservation", id: code, codeFormat }
            : { type: "ticket", id: code, codeFormat, addedAt }
        );
      return additions.length
        ? [...storedTickets, ...additions]
        : storedTickets;
    });
    // enrich image tickets in the background while preserving offline and removal behavior
    hydrateImageTickets(accepted, current.scope).catch(() => undefined);
    return accepted;
  };

  // merge decoded image codes and save them to the signed-in account
  const addDecodedTickets = async (scans: TicketCodeScan[]): Promise<void> => {
    const accepted = mergeDecodedTickets(scans);
    // signed-out wallets keep their device copy only
    if (accountSubject) {
      await syncUploadedTickets(accountSubject, accepted);
    }
  };

  // let the server read and save a pdf's tickets, then show what it added
  const importTicketPdf = async (file: File): Promise<void> => {
    // do not send documents before signed account and decoder are available
    if (!accountSubject || !pdfUploadEnabled) {
      setUploadError(
        getTicketPdfError(
          accountSubject ? undefined : new ApiError(401, undefined)
        )
      );
      return;
    }
    const { scope } = activeWallet.current;
    let token: string | undefined;
    let result: TicketPdfResult;
    try {
      token = await getTicketAccessToken();
      // never use a token acquired across an account switch
      if (activeWallet.current.scope !== scope) {
        return;
      }
      // refuse a request when auth could not supply the current token
      if (!token) {
        throw new ApiError(401, undefined);
      }
      result = await postTicketPdf(file, token);
    } catch (error) {
      // avoid showing a previous account's error on the active wallet
      if (activeWallet.current.scope === scope) {
        setUploadError(getTicketPdfError(error));
      }
      return;
    }
    // report only to the wallet that sent the pdf
    if (activeWallet.current.scope !== scope) {
      return;
    }
    // offer manual entry when no page held a readable code
    if (!result.tickets.length) {
      setManualEntry(true);
      setUploadError(
        "We couldn't find a barcode or QR code in your PDF. Enter the ticket code manually."
      );
      return;
    }
    // the account already holds these codes, so show them before the refresh lands
    mergeDecodedTickets(result.tickets.map(parseSavedTicketCode));
    setImportedPdf({
      scope,
      found: result.tickets.length,
      added: result.added,
    });
    // be explicit when some codes could not be read or saved
    if (result.partial) {
      setUploadError(
        "Found tickets were added, but some codes in the PDF couldn’t be read. Upload a screenshot of any missing tickets."
      );
    }
    await refreshUser(token).catch(() => undefined);
  };

  // dispatch the selected file without sending existing image scans to the server
  const uploadTicket = async (file: File): Promise<void> => {
    const { scope } = activeWallet.current;
    setUploadError(null);
    setImportedPdf(undefined);
    setUploading(true);
    try {
      // send pdfs to the server decoder instead of image barcode scanning
      if (isTicketPdf(file)) {
        await importTicketPdf(file);
        return;
      }
      try {
        const scanner = await loadImageBarcodeScanner();
        const reader = new scanner.BrowserMultiFormatReader(
          getWebScannerHints(scanner)
        );
        const result = await scanTicketImage(scanner, reader, file);
        // ignore a decoded document selected under a previous account or wallet mount
        if (activeWallet.current.scope !== scope) {
          return;
        }
        // add all distinct codes without depending on upstream status availability
        if (result.codes.length) {
          await addDecodedTickets(result.codes);
          // be explicit when a large image exceeds the bounded scanning budget
          if (result.partial) {
            setUploadError(
              "Found tickets were added, but the image scan reached its limit. Crop the remaining tickets and upload again."
            );
          }
          return;
        }
      } catch (error) {
        setUploadError(
          error instanceof Error
            ? error.message
            : "Unable to scan the ticket image."
        );
        return;
      }
      setManualEntry(true);
      setUploadError(
        "We couldn't find a barcode or QR code in that image. Try a sharper screenshot or enter the ticket code manually."
      );
    } finally {
      setUploading(false);
    }
  };

  // start browser scanner
  const startWebScanner = async (cameraId?: string): Promise<void> => {
    setScanning(true);
    setCameraError(null);
    setControls(null);
    let nextCameraId = cameraId ?? selectedCameraId;

    try {
      const scanner = await loadWebBarcodeScanner();
      const reader = new scanner.BrowserMultiFormatReader(
        getWebScannerHints(scanner)
      );
      const availableCameras =
        await scanner.BrowserCodeReader.listVideoInputDevices();
      setCameras(availableCameras);
      nextCameraId = nextCameraId ?? getPreferredCameraId(availableCameras);

      // selected camera cache
      if (nextCameraId) {
        setSelectedCameraId(nextCameraId);
      }

      reader.hints.set(scanner.DecodeHintType.TRY_HARDER, false);
      const nextControls = await reader.decodeFromVideoDevice(
        nextCameraId,
        previewRef.current ?? undefined,
        (result, error, controls) => {
          // scan result
          if (result) {
            stopScanning(controls);
            addCode(result.getText(), {
              codeFormat: getTicketCodeFormatFromZxing(
                result.getBarcodeFormat(),
                scanner.BarcodeFormat.QR_CODE
              ),
            });
          }
        }
      );
      setControls(nextControls);

      try {
        const refreshedCameras =
          await scanner.BrowserCodeReader.listVideoInputDevices();
        setCameras(refreshedCameras);
      } catch {}
    } catch (error) {
      console.error("Unable to start camera scanner", error);
      setCameraError("Camera unavailable. Check browser camera permissions.");
    }
  };

  // switch browser scanner camera
  const switchCamera = async (): Promise<void> => {
    let availableCameras = cameras;

    try {
      const scanner = await loadWebBarcodeScanner();
      availableCameras =
        await scanner.BrowserCodeReader.listVideoInputDevices();
      setCameras(availableCameras);
    } catch {}

    // alternate camera guard
    if (availableCameras.length < 2) {
      return;
    }

    const currentIndex = availableCameras.findIndex(
      ({ deviceId }) => deviceId === selectedCameraId
    );
    const nextIndex =
      currentIndex >= 0 ? (currentIndex + 1) % availableCameras.length : 0;
    const nextCameraId = availableCameras[nextIndex]?.deviceId;

    // next camera guard
    if (!nextCameraId) {
      return;
    }

    // active controls
    if (controls) {
      controls.stop();
      setControls(null);
    }

    setSelectedCameraId(nextCameraId);
    await startWebScanner(nextCameraId);
  };

  const scan = async () => {
    // device guard
    if (!device) {
      return;
    }
    setScanning(true);
    // web scanner
    if (device.platform === "web") {
      await startWebScanner();
    } else {
      try {
        const result = await CapacitorBarcodeScanner.scanBarcode({
          android: {
            scanningLibrary:
              CapacitorBarcodeScannerAndroidScanningLibrary.ZXING,
          },
          cameraDirection: CapacitorBarcodeScannerCameraDirection.BACK,
          hint: CapacitorBarcodeScannerTypeHint.ALL,
          scanInstructions: "Scan the ticket barcode or QR code",
        });
        // native result
        if (result.ScanResult) {
          addCode(result.ScanResult, {
            codeFormat: getTicketCodeFormatFromNative(result.format),
          });
        }
      } catch {
        console.error("Unable to scan barcode");
      } finally {
        setScanning(false);
      }
    }
  };

  const normalizedTickets = normalizeTicketList(tickets);
  const sortedTickets = sortTickets(normalizedTickets);
  const nearbyTerminal = terminals.find(
    (terminal) => terminal.id === nearbyTerminalId
  );
  const nearbyTicketGroups = nearbyTerminal
    ? getNearbyTicketGroups({
        favoriteRouteIds,
        location: nearbyTerminal.location,
        terminal: nearbyTerminal,
        terminals,
        tickets: sortedTickets,
      })
    : null;
  const activeTickets = nearbyTicketGroups
    ? nearbyTicketGroups.flatMap((group) => group.tickets)
    : sortedTickets.filter((ticket) => !isInvalidTicket(ticket));
  const invalidTickets = nearbyTicketGroups
    ? []
    : sortedTickets.filter(isInvalidTicket);
  const ticketCount = normalizedTickets.length;
  const navigation = getTicketNavigation(
    [...activeTickets, ...(showInvalidTickets ? invalidTickets : [])],
    visibleExpanded
  );
  // preserve focused navigation controls across ticket-keyed confirmation and refresh resets
  const navigateViewer = (direction: "previous" | "next"): void => {
    const ticket = navigation[direction];
    if (!ticket) {
      return;
    }
    const focused = document.activeElement;
    navigationFocus.current =
      focused instanceof HTMLElement &&
      Boolean(
        focused.closest(
          '[aria-label="Previous ticket"], [aria-label="Next ticket"]'
        )
      )
        ? direction
        : undefined;
    viewerArrival.current = { scope: activeWallet.current.scope, direction };
    selectOverlayTicket(ticket);
  };

  return (
    <Page publicTitle="Tickets">
      <SeoHelmet seo={getSeoMetadata("/tickets")} />

      <TicketsPublicContent
        showPurchaseLinks={!isManualEntry}
        tools={
          <>
            <div className="grid grid-cols-3 gap-2">
              <button
                onClick={() => scan()}
                className={HEADER_ACTION_CLASSES}
                type="button"
              >
                <span
                  className={clsx(HEADER_ACTION_ICON_CLASSES, "w-9 sm:w-10")}
                >
                  <ScanIcon className="inline-block" />
                </span>
                <span>
                  <span className="block text-sm font-black">Scan</span>
                  <span className="block text-xs font-semibold text-gray-600 dark:text-gray-300">
                    Camera
                  </span>
                </span>
              </button>
              <label
                className={clsx(
                  HEADER_ACTION_CLASSES,
                  "focus-within:outline focus-within:outline-2 focus-within:outline-offset-2",
                  isUploading && "cursor-wait"
                )}
              >
                <span className={clsx(HEADER_ACTION_ICON_CLASSES, "px-2")}>
                  {isUploading ? (
                    <SpinnerIcon aria-hidden="true" className="animate-spin" />
                  ) : (
                    <TicketUploadIcon />
                  )}
                </span>
                <span>
                  <span className="block text-sm font-black">Upload</span>
                  <span className="block text-xs font-semibold text-gray-600 dark:text-gray-300">
                    Ticket(s)
                  </span>
                </span>
                <input
                  type="file"
                  aria-label="Upload Ticket(s)"
                  // android pickers take the first type, and image first opens a photos-only picker
                  accept={
                    pdfUploadEnabled
                      ? "application/pdf,image/*,.pdf"
                      : "image/*"
                  }
                  disabled={isUploading}
                  onChange={(event) => {
                    const file = event.currentTarget.files?.[0];
                    event.currentTarget.value = "";
                    // dispatch only an actual selection
                    if (file) {
                      uploadTicket(file);
                    }
                  }}
                  className="sr-only"
                />
              </label>
              <button
                onClick={() => setManualEntry(true)}
                className={HEADER_ACTION_CLASSES}
                type="button"
              >
                <span
                  className={clsx(HEADER_ACTION_ICON_CLASSES, "w-9 sm:w-10")}
                >
                  <ManualIcon className="inline-block" />
                </span>
                <span>
                  <span className="block text-sm font-black">Manual</span>
                  <span className="block text-xs font-semibold text-gray-600 dark:text-gray-300">
                    Type code
                  </span>
                </span>
              </button>
            </div>

            {importedPdf?.scope === activeWallet.current.scope ? (
              <p role="status" className="text-sm font-semibold">
                {getPdfImportMessage(importedPdf.found, importedPdf.added)}
              </p>
            ) : null}

            {uploadError ? (
              <div
                role="status"
                className="flex items-start gap-3 rounded-2xl border border-yellow-medium bg-yellow-lightest p-3 text-sm font-bold text-gray-darkest dark:border-yellow-dark dark:bg-blue-dark dark:text-white"
              >
                <ErrorIcon className="mt-0.5 shrink-0" />
                <span>{uploadError}</span>
              </div>
            ) : null}

            {/* manual entry form */}
            {isManualEntry ? (
              <form
                className="grid grid-cols-2 gap-3 sm:grid-cols-[1fr_auto_auto] sm:items-end"
                onSubmit={(event) => {
                  // manual submit
                  event.preventDefault();
                  addCode(ticketNumber);
                  stopScanning();
                }}
              >
                <label className="col-span-2 flex flex-col gap-2 sm:col-span-1">
                  <span className="text-xs font-extrabold uppercase tracking-[0.18em] text-green-dark dark:text-green-light">
                    Ticket number
                  </span>
                  <input
                    autoFocus
                    className="field my-0 w-full rounded-xl border border-black/15 bg-white px-4 py-3 text-lg font-bold tracking-wide text-green-dark shadow-sm dark:border-white/20 dark:bg-blue-darkest dark:text-white"
                    type="text"
                    value={ticketNumber}
                    onChange={(event) => setTicketNumber(event.target.value)}
                    placeholder="Enter ticket code"
                  />
                </label>
                <button
                  className="button button-secondary"
                  onClick={() => setManualEntry(false)}
                  type="button"
                >
                  Cancel
                </button>
                <input
                  className="button button-primary"
                  type="submit"
                  value="Add Ticket"
                />
              </form>
            ) : null}
          </>
        }
      />

      {/* require a deliberate verified action after mailbox erasure */}
      {process.env.TICKET_EMAIL_SETUP_ENABLED === "1" && accountSubject ? (
        <TicketEmailResume key={accountSubject} onResume={resumeEmailImports} />
      ) : null}

      {/* development cannot issue delivery links so provide an explicit signed erasure action */}
      {process.env.TICKET_EMAIL_SETUP_ENABLED === "1" &&
      process.env.BASE_URL === "https://dev.ferry.fyi" &&
      accountSubject ? (
        <TicketEmailDevErase
          key={accountSubject}
          onErase={eraseDevelopmentMail}
        />
      ) : null}

      <div className="mt-5">
        <AppTeaser />
      </div>

      <section className="mt-5">
        {walletError ? (
          <p role="alert" className="mb-3 text-sm font-semibold">
            {walletError}
          </p>
        ) : null}
        <ul className="space-y-3">
          {tickets.length ? <LoginPrompt /> : null}
          {isAdding && (
            <li className="overflow-hidden rounded-2xl border border-[rgba(0,0,0,0.08)] bg-white p-4 shadow-sm dark:border-[rgba(255,255,255,0.08)] dark:bg-[#00202a]">
              <div className="flex items-center gap-4">
                <div className="h-12 w-12 animate-pulse rounded-2xl bg-green-lightest dark:bg-white/10" />
                <div className="flex-1 space-y-2">
                  <div className="h-4 w-32 animate-pulse rounded-full bg-darken-lowest dark:bg-white/10" />
                  <div className="h-3 w-48 animate-pulse rounded-full bg-darken-lowest dark:bg-white/10" />
                </div>
              </div>
            </li>
          )}
          {!ticketCount && !isAdding && (
            <li className="rounded-2xl border border-dashed border-[rgba(0,0,0,0.16)] bg-white/70 p-6 text-center shadow-sm dark:border-[rgba(255,255,255,0.18)] dark:bg-[#00202a]/70">
              <div className="mx-auto mb-3 flex h-14 w-14 items-center justify-center rounded-2xl bg-green-lightest text-2xl text-green-dark dark:bg-white/10 dark:text-green-light">
                <ScanIcon />
              </div>
              <h3 className="text-xl font-black text-green-dark dark:text-green-light">
                No saved tickets yet
              </h3>
              <p className="mx-auto mt-2 max-w-sm text-sm font-semibold text-gray-dark dark:text-white/65">
                Scan a barcode or QR code, upload{" "}
                {pdfUploadEnabled ? "a photo or eligible PDF" : "a photo"}, or
                enter a ticket code manually to build your ferry wallet.
              </p>
            </li>
          )}
          {/* active tickets */}
          {nearbyTicketGroups
            ? nearbyTicketGroups.map((group) => (
                <li key={group.id}>
                  <h3 className="mb-2 text-sm font-black uppercase tracking-[0.16em] text-green-dark dark:text-green-light">
                    {group.label}
                  </h3>
                  <ul className="space-y-3">
                    {group.tickets.map((ticket) => (
                      <ErrorBoundary
                        className="my-4"
                        fallbackTitle="Ticket crashed"
                        fallbackMessage="This ticket could not be shown. Your other tickets are still available."
                        key={ticket.id}
                        resetKey={ticket.id}
                      >
                        <Ticket
                          ticket={ticket}
                          onClick={() => openOverlay(ticket)}
                        />
                      </ErrorBoundary>
                    ))}
                  </ul>
                </li>
              ))
            : activeTickets.map((ticket) => (
                <ErrorBoundary
                  className="my-4"
                  fallbackTitle="Ticket crashed"
                  fallbackMessage="This ticket could not be shown. Your other tickets are still available."
                  key={ticket.id}
                  resetKey={ticket.id}
                >
                  <Ticket ticket={ticket} onClick={() => openOverlay(ticket)} />
                </ErrorBoundary>
              ))}
          {invalidTickets.length ? (
            <li>
              <button
                className={clsx(
                  "flex w-full items-center justify-between rounded-2xl",
                  "border border-[rgba(0,0,0,0.08)] bg-white px-4 py-3",
                  "text-left text-gray-darkest shadow-sm",
                  "dark:border-[rgba(255,255,255,0.08)] dark:bg-[#00202a]",
                  "dark:text-white"
                )}
                onClick={() => setShowInvalidTickets((isShown) => !isShown)}
                type="button"
              >
                <span>
                  <span className="block text-sm font-black uppercase tracking-[0.16em] text-red-dark dark:text-red-light">
                    Invalid tickets
                  </span>
                  <span className="block text-sm font-semibold text-gray-dark dark:text-white/65">
                    {invalidTickets.length} hidden{" "}
                    {invalidTickets.length === 1 ? "ticket" : "tickets"}
                  </span>
                </span>
                <span className="text-sm font-black text-green-dark dark:text-green-light">
                  {showInvalidTickets ? "Hide" : "Show"}
                </span>
              </button>
            </li>
          ) : null}
          {/* invalid tickets */}
          {showInvalidTickets
            ? invalidTickets.map((ticket) => (
                <ErrorBoundary
                  className="my-4"
                  fallbackTitle="Ticket crashed"
                  fallbackMessage="This ticket could not be shown. Your other tickets are still available."
                  key={ticket.id}
                  resetKey={ticket.id}
                >
                  <Ticket ticket={ticket} onClick={() => openOverlay(ticket)} />
                </ErrorBoundary>
              ))
            : null}
        </ul>
      </section>
      {/* keep the position announcement mounted while ticket-specific dialog state resets */}
      <span className="sr-only" aria-live="polite" aria-atomic="true">
        {visibleExpanded && navigation.total > 1
          ? `Ticket ${navigation.position} of ${navigation.total}`
          : ""}
      </span>
      {visibleExpanded && (
        <Suspense fallback={<TicketOverlayLoadingState />}>
          <BarcodeOverlay
            key={`${accountSubject ?? "device"}:${visibleExpanded.type}:${visibleExpanded.id}`}
            ticket={visibleExpanded}
            position={navigation.position}
            total={navigation.total}
            initialNavigationFocus={navigationFocus.current}
            arrivalDirection={
              viewerArrival.current?.scope === activeWallet.current.scope
                ? viewerArrival.current.direction
                : undefined
            }
            onPrevious={
              navigation.previous ? () => navigateViewer("previous") : undefined
            }
            onNext={navigation.next ? () => navigateViewer("next") : undefined}
            onRefresh={
              visibleExpanded.type === "ticket"
                ? () => refreshTicket(visibleExpanded)
                : undefined
            }
            onClose={() => closeOverlay()}
            onDelete={removeTicket}
          />
        </Suspense>
      )}

      <video
        ref={previewRef}
        className="fixed inset-0 z-20 h-full w-full bg-black object-cover"
        style={{
          display: isScanning && device.platform === "web" ? "block" : "none",
        }}
      />

      {isScanning && device.platform === "web" && (
        <div className="fixed inset-0 z-30 flex flex-col justify-between bg-[linear-gradient(180deg,rgba(0,20,26,0.74)_0%,rgba(0,20,26,0.12)_34%,rgba(0,20,26,0.72)_100%)] px-5 py-6 text-white">
          <div className="relative z-10 flex justify-end">
            <button
              aria-label="Close scanner"
              className="flex h-12 w-12 items-center justify-center rounded-2xl border border-white/20 bg-black/35 text-xl shadow-lg backdrop-blur transition hover:bg-black/50"
              onClick={() => stopScanning()}
              type="button"
            >
              <StopIcon />
            </button>
          </div>

          <div className="pointer-events-none relative z-10 flex flex-1 flex-col items-center justify-center gap-5 py-8">
            {controls ? (
              <div className="relative z-20 text-center drop-shadow-lg">
                <p className="text-2xl font-black">Scan your ticket</p>
                <p className="mt-2 text-sm font-semibold text-white/80">
                  Center the barcode or QR code inside the frame.
                </p>
              </div>
            ) : null}
            <div className="relative flex aspect-[1.55/1] w-full max-w-sm items-center justify-center rounded-3xl border-2 border-white/75 shadow-[0_0_0_9999px_rgba(0,0,0,0.22)]">
              <span className="absolute -left-1 -top-1 h-12 w-12 rounded-tl-3xl border-l-4 border-t-4 border-yellow-lightest" />
              <span className="absolute -right-1 -top-1 h-12 w-12 rounded-tr-3xl border-r-4 border-t-4 border-yellow-lightest" />
              <span className="absolute -bottom-1 -left-1 h-12 w-12 rounded-bl-3xl border-b-4 border-l-4 border-yellow-lightest" />
              <span className="absolute -bottom-1 -right-1 h-12 w-12 rounded-br-3xl border-b-4 border-r-4 border-yellow-lightest" />
              {controls ? null : (
                <div className="px-6 text-center drop-shadow-lg">
                  {cameraError ? (
                    <ErrorIcon className="mx-auto mb-3 text-4xl text-yellow-lightest" />
                  ) : (
                    <SpinnerIcon className="mx-auto mb-3 animate-spin text-4xl text-yellow-lightest" />
                  )}
                  <h2 className="text-xl font-black">
                    {cameraError ? "Camera unavailable" : "Starting camera"}
                  </h2>
                  <p className="mt-2 text-sm font-semibold text-white/80">
                    {cameraError ?? "Allow camera access to start scanning."}
                  </p>
                </div>
              )}
            </div>
          </div>

          <div className="relative z-10 flex justify-end">
            <button
              aria-label="Switch camera"
              className={clsx(
                "flex h-14 w-14 shrink-0 items-center justify-center",
                "rounded-2xl border border-white/20 bg-yellow-lightest",
                "text-2xl text-green-dark shadow-lg transition",
                "hover:-translate-y-0.5 hover:bg-white",
                {
                  "cursor-not-allowed opacity-45": cameras.length < 2,
                }
              )}
              disabled={cameras.length < 2}
              onClick={() => switchCamera()}
              type="button"
            >
              <SyncIcon />
            </button>
          </div>
        </div>
      )}
    </Page>
  );
};
