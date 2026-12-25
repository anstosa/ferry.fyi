import { Share } from "@capacitor/share";
import { BrowserQRCodeSvgWriter } from "@zxing/browser";
import { EncodeHintType } from "@zxing/library";
import clsx from "clsx";
import JsBarcode from "jsbarcode";
import { DateTime } from "luxon";
import React, {
  type CSSProperties,
  ReactElement,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import {
  ReservationAccount,
  TicketCodeFormat,
  TicketStorage,
} from "shared/contracts/tickets";
import { pluralize } from "shared/lib/strings";
import {
  getTicketDisplayInfo,
  getTicketLookupId,
  getTicketProductKind,
  getWave2GoTicketLookupUrl,
} from "shared/lib/tickets";

import { FreshnessPill } from "~/components/FreshnessPill";
import { toAddedDateString } from "~/lib/date";
import logo from "~/static/images/icon_monochrome.png";
import CheckIcon from "~/static/images/icons/solid/check.svg";
import PreviousIcon from "~/static/images/icons/solid/chevron-left.svg";
import NextIcon from "~/static/images/icons/solid/chevron-right.svg";
import CopyIcon from "~/static/images/icons/solid/copy.svg";
import ExternalLinkIcon from "~/static/images/icons/solid/external-link-alt.svg";
import ShareIcon from "~/static/images/icons/solid/share-alt.svg";
import SpinnerIcon from "~/static/images/icons/solid/spinner-third.svg";
import StopIcon from "~/static/images/icons/solid/times.svg";
import RemoveIcon from "~/static/images/icons/solid/trash.svg";
import WSDOTIcon from "~/static/images/icons/wsdot.svg";

import { useTicketSwipe } from "./useTicketSwipe";

interface Props {
  ticket: TicketStorage | ReservationAccount;
  onDelete: (ticket: TicketStorage | ReservationAccount) => Promise<void>;
  onRefresh?: () => Promise<void>;
  onClose: () => void;
  onPrevious?: () => void;
  onNext?: () => void;
  initialNavigationFocus?: "previous" | "next";
  arrivalDirection?: "previous" | "next";
  position?: number;
  total?: number;
}

interface ConfirmationState {
  action: "share" | "delete";
  message: string;
  primaryLabel: string;
  title: string;
}

interface ConfirmationDialogProps {
  confirmation: ConfirmationState | null;
  errorMessage: string | null;
  isSubmitting: boolean;
  onCancel: () => void;
  onConfirm: () => Promise<void>;
}

interface ManualTicketLookupProps {
  ticketId: string | undefined;
  visible: boolean;
}

interface TicketRefreshState {
  isRefreshing: boolean;
  refresh: () => Promise<void>;
  refreshError: boolean;
}

interface PassDetail {
  label: string;
  tone: "green" | "red" | "yellow";
}

const QR_CODE_SIZE = 224;
const QR_CODE_HINTS = new Map([[EncodeHintType.MARGIN, 0]]);
const PASS_DETAIL_CLASSES: Record<PassDetail["tone"], string> = {
  green: "bg-green-lightest text-green-dark",
  red: "bg-red-light text-red-dark",
  yellow: "bg-yellow-lightest text-yellow-darkest",
};
const LIGHT_SURFACE_SECONDARY_BUTTON = "button-light-surface";
const MANUAL_LOOKUP_BUTTON_CLASSES =
  "button w-full border-blue-dark bg-blue-dark text-white " +
  "hover:border-blue-dark hover:bg-blue-medium hover:text-white";
const COPIED_TICKET_BUTTON_CLASSES =
  "button w-full border-green-dark bg-green-dark text-white " +
  "hover:border-green-dark hover:bg-green-light hover:text-white";

// get display title
const getTicketTitle = (ticket: TicketStorage | ReservationAccount): string => {
  // reservation title
  if (ticket.type === "reservation") {
    return getWsfTicketTitle(ticket);
  }

  return getTicketDisplayInfo({
    description: ticket.description,
    fallbackTitle: getWsfTicketTitle(ticket),
    name: ticket.name,
    plu: ticket.plu || ticket.id,
  }).title;
};

// get display subtitle
const getTicketSubtitle = (
  ticket: TicketStorage | ReservationAccount
): string => {
  // reservation subtitle
  if (ticket.type === "reservation") {
    return `Same ${getTicketCodeLabel(ticket)} for all reservations`;
  }

  // QR value subtitle
  if (ticket.codeFormat === "qr") {
    return ticket.id;
  }

  return (
    getTicketDisplayInfo({
      description: ticket.description,
      fallbackTitle: getWsfTicketTitle(ticket),
      name: ticket.name,
      plu: ticket.plu || ticket.id,
    }).subtitle ||
    ticket.plu ||
    ticket.id
  );
};

// get display route
const getTicketRouteName = (
  ticket: TicketStorage | ReservationAccount
): string | undefined => {
  // reservation route guard
  if (ticket.type === "reservation") {
    return undefined;
  }

  return getTicketDisplayInfo({
    description: ticket.description,
    fallbackTitle: getWsfTicketTitle(ticket),
    name: ticket.name,
    plu: ticket.plu || ticket.id,
  }).routeName;
};

// get display code label
const getTicketCodeLabel = (
  ticket: TicketStorage | ReservationAccount
): string => {
  // QR code label
  if (ticket.codeFormat === "qr") {
    return "QR code";
  }

  return "barcode";
};

// get WSF product title
const getWsfTicketTitle = (
  ticket: TicketStorage | ReservationAccount
): string => {
  // reservation title
  if (ticket.type === "reservation") {
    return "WSF Reservation Account";
  }

  const productKind = getTicketProductKind(ticket);
  if (productKind === "multi-ride") {
    return "WSF Multi-Ride Pass";
  }
  if (productKind === "single-ride") {
    return "WSF Single-Ride Pass";
  }
  return "WSF Ticket";
};

// format pass date
const formatPassExpirationDate = (expirationDate: DateTime): string =>
  expirationDate.toFormat("dd/MM/yyyy");

// expiration status
const getExpirationDetail = (expirationDate: DateTime): PassDetail => {
  const expirationDay = expirationDate.startOf("day");
  const today = DateTime.local().startOf("day");
  const daysUntilExpiration = Math.floor(
    expirationDay.diff(today, "days").days
  );
  const formattedExpirationDate = formatPassExpirationDate(expirationDate);

  // expired pass
  if (daysUntilExpiration < 0) {
    return {
      label: `Expired ${formattedExpirationDate}`,
      tone: "red",
    };
  }

  // safe expiration window
  if (daysUntilExpiration >= 7) {
    return {
      label: `Expires ${formattedExpirationDate}`,
      tone: "green",
    };
  }

  // warning expiration window
  if (daysUntilExpiration >= 1) {
    return {
      label: `Expires ${formattedExpirationDate}`,
      tone: "yellow",
    };
  }

  return {
    label: `Expires ${formattedExpirationDate}`,
    tone: "yellow",
  };
};

// ride status
const getRideDetail = (
  usesRemaining: number,
  isMultiRide: boolean
): PassDetail => {
  // single ride state
  if (!isMultiRide) {
    return {
      label: usesRemaining > 0 ? "Unused" : "Used",
      tone: usesRemaining > 0 ? "green" : "red",
    };
  }

  // plenty of rides
  if (usesRemaining >= 5) {
    return {
      label: `${pluralize(usesRemaining, "ride")} remaining`,
      tone: "green",
    };
  }

  // low rides
  if (usesRemaining >= 1) {
    return {
      label: `${pluralize(usesRemaining, "ride")} remaining`,
      tone: "yellow",
    };
  }

  return {
    label: `${pluralize(usesRemaining, "ride")} remaining`,
    tone: "red",
  };
};

// pass detail labels
const getPassDetails = (
  ticket: TicketStorage | ReservationAccount
): PassDetail[] => {
  // ticket detail guard
  if (ticket.type !== "ticket") {
    return [];
  }

  const details: PassDetail[] = [];
  const isMultiRide = getTicketProductKind(ticket) === "multi-ride";

  // usage label first
  if (typeof ticket.usesRemaining === "number") {
    details.push(getRideDetail(ticket.usesRemaining, isMultiRide));
  }

  // expiration label
  if (typeof ticket.expirationDate === "number") {
    details.push(
      getExpirationDetail(DateTime.fromMillis(ticket.expirationDate))
    );
  }

  return details;
};

// trim QR whitespace
const trimQrSvgPadding = (svg: SVGSVGElement): void => {
  const rects = Array.from(svg.querySelectorAll("rect"));

  // empty SVG guard
  if (rects.length === 0) {
    return;
  }

  let minX = Number.POSITIVE_INFINITY;
  let minY = Number.POSITIVE_INFINITY;
  let maxX = 0;
  let maxY = 0;

  rects.forEach((rect) => {
    const x = Number(rect.getAttribute("x"));
    const y = Number(rect.getAttribute("y"));
    const width = Number(rect.getAttribute("width"));
    const height = Number(rect.getAttribute("height"));

    // invalid rect guard
    if (
      Number.isNaN(x) ||
      Number.isNaN(y) ||
      Number.isNaN(width) ||
      Number.isNaN(height)
    ) {
      return;
    }

    minX = Math.min(minX, x);
    minY = Math.min(minY, y);
    maxX = Math.max(maxX, x + width);
    maxY = Math.max(maxY, y + height);
  });

  // bounds guard
  if (!Number.isFinite(minX) || !Number.isFinite(minY)) {
    return;
  }

  svg.setAttribute("viewBox", `${minX} ${minY} ${maxX - minX} ${maxY - minY}`);
  svg.setAttribute("preserveAspectRatio", "xMidYMid meet");
};

// render QR code
const renderQrCode = (container: HTMLDivElement, code: string): void => {
  const writer = new BrowserQRCodeSvgWriter();
  const svg = writer.write(code, QR_CODE_SIZE, QR_CODE_SIZE, QR_CODE_HINTS);
  svg.setAttribute("class", "h-auto max-w-full");
  // snap module edges to screen pixels so adjacent black squares have no antialiasing seams
  svg.setAttribute("shape-rendering", "crispEdges");
  svg.style.width = "min(224px, var(--ticket-code-max-size, 224px))";
  trimQrSvgPadding(svg);
  container.replaceChildren(svg);
};

// render barcode
const renderBarcode = (
  container: HTMLDivElement,
  code: string,
  codeFormat: TicketCodeFormat
): void => {
  // QR render path
  if (codeFormat === "qr") {
    renderQrCode(container, code);
    return;
  }

  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");

  try {
    // eslint-disable-next-line new-cap
    JsBarcode(svg, code, {
      background: "transparent",
      displayValue: true,
      font: "monospace",
      fontOptions: "bold",
      fontSize: 16,
      height: 96,
      margin: 0,
      textMargin: 12,
      width: 2,
    });
    svg.setAttribute("class", "h-auto max-w-full");
    svg.style.maxHeight = "var(--ticket-code-max-size, none)";
    container.replaceChildren(svg);
  } catch {
    renderQrCode(container, code);
  }
};

// manage ticket refresh
const useTicketRefresh = (
  ticket: TicketStorage | ReservationAccount,
  onRefresh: Props["onRefresh"]
): TicketRefreshState => {
  const autoRefreshTicketIdRef = useRef<string | null>(null);
  const [isRefreshing, setRefreshing] = useState(false);
  const [refreshError, setRefreshError] = useState(false);

  // refresh ticket details
  const refresh = useCallback(async (): Promise<void> => {
    // missing refresh guard
    if (!onRefresh) {
      return;
    }
    setRefreshing(true);
    setRefreshError(false);
    try {
      await onRefresh();
    } catch (error) {
      setRefreshError(true);
      throw error;
    } finally {
      setRefreshing(false);
    }
  }, [onRefresh]);

  // refresh newly opened tickets
  useEffect(() => {
    // automatic refresh guard
    if (
      ticket.type !== "ticket" ||
      !onRefresh ||
      autoRefreshTicketIdRef.current === ticket.id
    ) {
      return;
    }
    autoRefreshTicketIdRef.current = ticket.id;
    refresh().catch(console.error);
  }, [onRefresh, refresh, ticket.id, ticket.type]);

  return { isRefreshing, refresh, refreshError };
};

// render manual ticket lookup
const ManualTicketLookup = ({
  ticketId,
  visible,
}: ManualTicketLookupProps): ReactElement | null => {
  const [copyState, setCopyState] = useState<"idle" | "copied" | "error">(
    "idle"
  );
  const ticketLookupId = ticketId ? getTicketLookupId(ticketId) : undefined;

  // copy ticket number
  const copyTicketNumber = async (): Promise<void> => {
    // clipboard guard
    if (!ticketLookupId || !navigator.clipboard) {
      setCopyState("error");
      return;
    }
    try {
      await navigator.clipboard.writeText(ticketLookupId);
      setCopyState("copied");
    } catch {
      setCopyState("error");
    }
  };

  // start ticket number copy
  const handleCopyTicketNumber = (): void => {
    copyTicketNumber().catch(() => undefined);
  };

  // visibility guard
  if (!visible) {
    return null;
  }

  const copied = copyState === "copied";

  return (
    <section
      aria-labelledby="ticket-lookup-error-title"
      className="mt-5 rounded-2xl border-2 border-blue-medium bg-blue-lightest p-4 text-left"
    >
      <h3
        className="text-lg font-black text-blue-dark"
        id="ticket-lookup-error-title"
      >
        Automatic lookup failed
      </h3>
      <p className="mt-1 text-sm font-semibold leading-relaxed text-gray-darkest">
        Manually check ticket status:
      </p>
      <ol className="mt-3 space-y-3">
        <li className="grid grid-cols-[1.75rem_1fr] items-center gap-2">
          <span className="flex h-7 w-7 items-center justify-center rounded-full bg-blue-dark text-sm font-black text-white">
            1
          </span>
          <button
            aria-label={copied ? "Ticket number copied" : "Copy ticket number"}
            className={
              copied
                ? COPIED_TICKET_BUTTON_CLASSES
                : MANUAL_LOOKUP_BUTTON_CLASSES
            }
            onClick={handleCopyTicketNumber}
            type="button"
          >
            {copied ? (
              <CheckIcon className="ticket-copy-check-icon" />
            ) : (
              <CopyIcon />
            )}
            {copied ? "Ticket number copied" : "Copy ticket number"}
          </button>
        </li>
        <li className="grid grid-cols-[1.75rem_1fr] items-center gap-2">
          <span className="flex h-7 w-7 items-center justify-center rounded-full bg-blue-dark text-sm font-black text-white">
            2
          </span>
          <a
            className={MANUAL_LOOKUP_BUTTON_CLASSES}
            href={getWave2GoTicketLookupUrl()}
            rel="noreferrer"
            target="_blank"
          >
            <ExternalLinkIcon />
            Go to WSF ticket lookup
          </a>
        </li>
      </ol>
      <p
        aria-live="polite"
        className="mt-2 text-center text-xs font-bold text-red-dark"
      >
        {copyState === "error"
          ? "Could not copy the ticket number. Try again."
          : null}
      </p>
    </section>
  );
};

// render confirmation dialog
const ConfirmationDialog = ({
  confirmation,
  errorMessage,
  isSubmitting,
  onCancel,
  onConfirm,
}: ConfirmationDialogProps): ReactElement | null => {
  // confirmation guard
  if (!confirmation) {
    return null;
  }

  // contain dialog clicks
  const stopDialogClick = (event: React.MouseEvent<HTMLDivElement>): void => {
    event.stopPropagation();
  };

  return (
    <div
      aria-labelledby="ticket-confirmation-title"
      aria-modal="true"
      className="absolute inset-0 z-30 flex items-center justify-center bg-[rgba(0,20,26,0.86)] px-5 backdrop-blur-md"
      onClick={stopDialogClick}
      role="dialog"
    >
      <div className="w-full max-w-sm rounded-3xl border border-white/15 bg-white p-5 text-gray-darkest shadow-2xl">
        <h3
          className="text-xl font-black text-green-dark"
          id="ticket-confirmation-title"
        >
          {confirmation.title}
        </h3>
        <p className="mt-3 text-sm font-semibold leading-relaxed text-gray-dark">
          {confirmation.message}
        </p>
        {errorMessage ? (
          <p
            aria-live="assertive"
            className="mt-3 rounded-xl bg-red-light px-3 py-2 text-sm font-bold text-red-dark"
            role="alert"
          >
            {errorMessage}
          </p>
        ) : null}
        <div className="mt-5 grid grid-cols-2 gap-3">
          <button
            aria-label="Cancel confirmation"
            className={clsx("button", LIGHT_SURFACE_SECONDARY_BUTTON)}
            disabled={isSubmitting}
            onClick={onCancel}
            type="button"
          >
            Cancel
          </button>
          <button
            aria-label={
              confirmation.action === "delete"
                ? "Confirm removal"
                : "Confirm sharing"
            }
            className={clsx("button", {
              "button-primary": confirmation.action === "share",
              "button-danger": confirmation.action === "delete",
            })}
            disabled={isSubmitting}
            onClick={onConfirm}
            type="button"
          >
            {isSubmitting ? (
              <>
                <SpinnerIcon className="animate-spin" />
                Removing…
              </>
            ) : (
              confirmation.primaryLabel
            )}
          </button>
        </div>
      </div>
    </div>
  );
};

// render one scannable ticket with non-destructive navigation controls
export const BarcodeOverlay = ({
  ticket,
  onClose,
  onDelete,
  onRefresh,
  onPrevious,
  onNext,
  initialNavigationFocus,
  arrivalDirection,
  position = 1,
  total = 1,
}: Props): ReactElement | null => {
  const codeContainerRef = useRef<HTMLDivElement | null>(null);
  const contentRef = useRef<HTMLDivElement | null>(null);
  const previousButtonRef = useRef<HTMLButtonElement>(null);
  const nextButtonRef = useRef<HTMLButtonElement>(null);
  const closeButtonRef = useRef<HTMLButtonElement>(null);
  const wideCloseButtonRef = useRef<HTMLButtonElement>(null);
  const ticketTitle = getTicketTitle(ticket);
  const ticketSubtitle = getTicketSubtitle(ticket);
  const ticketRouteName = getTicketRouteName(ticket);
  const addedLabel =
    ticket.type === "ticket" && typeof ticket.addedAt === "number"
      ? `Added ${toAddedDateString(DateTime.fromMillis(ticket.addedAt))}`
      : null;
  const isQrCode = ticket.codeFormat === "qr";
  // account theme variant
  const isReservationAccount = ticket.type === "reservation";
  // multi-ride theme variant
  const isMultiRideProduct =
    ticket.type === "ticket" && getTicketProductKind(ticket) === "multi-ride";
  const passDetails = getPassDetails(ticket);
  const [confirmation, setConfirmation] = useState<ConfirmationState | null>(
    null
  );
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [isDeleting, setDeleting] = useState(false);
  const hasNeighbors = total > 1 && Boolean(onPrevious || onNext);
  const swipeTouchAction = hasNeighbors && "touch-pan-y touch-pinch-zoom";
  const swipe = useTicketSwipe({
    enabled: hasNeighbors && !confirmation && !isDeleting,
    onPrevious,
    onNext,
    arrivalDirection,
  });
  // preserve focus on navigation after replacing the previously opened ticket
  useEffect(() => {
    // ordinary wallet opens must not steal focus for the swipe hint
    if (!initialNavigationFocus) {
      return;
    }
    const navigation =
      initialNavigationFocus === "next"
        ? [nextButtonRef.current, previousButtonRef.current]
        : [previousButtonRef.current, nextButtonRef.current];
    const close = [closeButtonRef.current, wideCloseButtonRef.current].find(
      (button) => Boolean(button?.getClientRects().length)
    );
    const target =
      navigation.find((button) => button && !button.disabled) ??
      close ??
      closeButtonRef.current;
    target?.focus({ preventScroll: true });
  }, [initialNavigationFocus]);
  const { isRefreshing, refresh, refreshError } = useTicketRefresh(
    ticket,
    onRefresh
  );
  const automaticLookupFailed =
    ticket.type === "ticket" &&
    !isRefreshing &&
    (refreshError || typeof ticket.sourceUpdatedAt !== "number");

  let refreshControl: ReactElement | null = null;
  if (
    ticket.type === "ticket" &&
    typeof ticket.sourceUpdatedAt === "number" &&
    onRefresh
  ) {
    refreshControl = (
      <FreshnessPill
        className="relative z-10 mt-3 bg-white shadow-lg"
        isRefreshing={isRefreshing}
        onClick={() => {
          refresh().catch(console.error);
        }}
        sourceUpdatedAt={ticket.sourceUpdatedAt}
      />
    );
  }

  useEffect(() => {
    const codeContainer = codeContainerRef.current;

    // code render guard
    if (codeContainer && ticket?.id) {
      renderBarcode(codeContainer, ticket.id, ticket.codeFormat ?? "barcode");
    }
  }, [ticket?.codeFormat, ticket?.id]);

  // fit the whole code and its quiet area within short or resized scrollports
  useLayoutEffect(() => {
    const content = contentRef.current;
    const code = codeContainerRef.current;
    // detached viewers have no layout to measure
    if (!content || !code) {
      return;
    }
    // reserve the surrounding white padding and border without scaling ordinary tickets
    const fitCode = (): void => {
      // hidden layouts should retain the normal code size until measurable
      if (content.clientHeight > 0) {
        code.style.setProperty(
          "--ticket-code-max-size",
          `${Math.max(1, content.clientHeight - 34)}px`
        );
      }
    };
    fitCode();
    const observer =
      typeof ResizeObserver === "function" ? new ResizeObserver(fitCode) : null;
    observer?.observe(content);
    window.addEventListener("resize", fitCode);
    // release layout subscriptions with the keyed ticket viewer
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", fitCode);
    };
  }, []);

  // track whether we have native sharing available
  const [canShare, setShare] = useState<boolean>(false);
  useEffect(() => {
    // initialize sharing
    const initShare = async () => {
      const { value: canShare } = await Share.canShare();
      setShare(canShare);
    };
    initShare();
  }, []);

  // missing ticket guard
  if (!ticket) {
    return null;
  }

  // share current ticket immediately
  const shareTicketNow = async () => {
    const sharedText = ticketTitle;
    const query = new URLSearchParams({
      add: ticket.id,
      format: ticket.codeFormat ?? "barcode",
    });

    try {
      await Share.share({
        title: "Shared Ticket on Ferry FYI",
        text: sharedText,
        url: `${process.env.BASE_URL}/tickets?${query.toString()}`,
        dialogTitle: sharedText,
      });
    } catch (error) {
      console.error("Failed to share", error);
    }
  };

  // share current ticket
  const shareTicket = async (event: React.MouseEvent<HTMLButtonElement>) => {
    event.stopPropagation();

    // reservation warning
    if (ticket.type === "reservation") {
      setConfirmation({
        action: "share",
        message:
          "Reservation account codes do not change. Sharing this code will also give the recipient access to any future reservations you make.",
        primaryLabel: "Share anyway",
        title: "Share reservation account?",
      });
      return;
    }

    await shareTicketNow();
  };

  // delete confirmation
  const deleteTicket = (event: React.MouseEvent<HTMLButtonElement>) => {
    event.stopPropagation();
    setDeleteError(null);

    if (ticket.type === "reservation") {
      setConfirmation({
        action: "delete",
        message:
          "Reservation account codes do not change. Removing this account will remove access to the saved barcode for current and future reservations.",
        primaryLabel: "Remove",
        title: "Remove reservation account?",
      });
      return;
    }

    setConfirmation({
      action: "delete",
      message: "This removes the saved ticket and its barcode from Ferry FYI.",
      primaryLabel: "Remove",
      title: "Remove ticket?",
    });
  };

  // run confirmation action
  const confirmAction = async (): Promise<void> => {
    // missing confirmation guard
    if (!confirmation || isDeleting) {
      return;
    }

    // share confirmation
    if (confirmation.action === "share") {
      setConfirmation(null);
      await shareTicketNow();
      return;
    }

    setDeleting(true);
    setDeleteError(null);
    try {
      await onDelete(ticket);
      setDeleting(false);
      setConfirmation(null);
    } catch (error) {
      setDeleting(false);
      setDeleteError(
        ticket.type === "reservation"
          ? "Could not remove this reservation account. Try again."
          : "Could not remove this ticket. Try again."
      );
      console.error("Failed to remove saved ticket", error);
    }
  };

  // cancel confirmation
  const cancelConfirmation = (): void => {
    // pending deletion guard
    if (isDeleting) {
      return;
    }
    setDeleteError(null);
    setConfirmation(null);
  };

  return (
    <div
      className={clsx(
        "fixed inset-0 z-20 flex h-[100dvh] w-full flex-col items-center justify-center overflow-hidden",
        "gap-3 bg-[rgba(0,20,26,0.86)] px-4 pb-[max(1rem,env(safe-area-inset-bottom))] pt-4 backdrop-blur-md",
        swipeTouchAction
      )}
      onClick={() => onClose()}
      {...swipe.handlers}
    >
      {/* wide close control */}
      <button
        aria-label="Close ticket"
        className="button button-glass button-icon-only focus-visible:ring-2 focus-visible:ring-white focus-visible:ring-offset-2 focus-visible:ring-offset-[#00202a] absolute right-5 top-5 hidden text-2xl sm:flex"
        onClick={(event) => {
          // avoid a second close from the backdrop
          event.stopPropagation();
          onClose();
        }}
        ref={wideCloseButtonRef}
        type="button"
      >
        <StopIcon className="text-xl" />
      </button>
      <div className="relative flex min-h-0 w-full max-w-lg flex-1 flex-col items-center justify-center">
        {/* clip slides at the card edge plus a small shadow gutter rather than the viewport */}
        <div
          className="relative grid min-h-0 max-h-full w-full max-w-lg grid-rows-[minmax(0,1fr)] justify-items-center"
          style={{ clipPath: "inset(-24px)" }}
        >
          {/* reveal only a decorative neighbor edge and never a second ticket code */}
          {swipe.reveal ? (
            <div
              aria-hidden="true"
              className={clsx(
                "pointer-events-none col-start-1 row-start-1 my-3 flex w-full items-center rounded-3xl bg-green-dark px-2 text-white shadow-xl sm:px-3",
                swipe.reveal === "next" ? "justify-end" : "justify-start"
              )}
            >
              {swipe.reveal === "next" ? <NextIcon /> : <PreviousIcon />}
            </div>
          ) : null}
          <div
            className={clsx(
              "relative col-start-1 row-start-1 flex min-h-0 max-h-full w-full max-w-lg flex-col overflow-hidden rounded-3xl shadow-2xl",
              "border border-white/15 bg-white text-gray-darkest",
              "motion-safe:[transform:translateX(var(--ticket-swipe-offset))]",
              swipeTouchAction,
              !swipe.dragging &&
                "motion-safe:transition-transform motion-safe:duration-200 motion-safe:ease-out"
            )}
            onClick={(event) => event.stopPropagation()}
            ref={swipe.cardRef}
            style={
              {
                "--ticket-swipe-offset": `${swipe.offset}px`,
              } as CSSProperties
            }
          >
            {/* tight close control */}
            <button
              aria-label="Close ticket"
              className="button button-glass button-icon-only focus-visible:ring-2 focus-visible:ring-white focus-visible:ring-offset-2 focus-visible:ring-offset-[#00202a] absolute right-4 top-4 z-10 text-2xl sm:hidden"
              onClick={() => onClose()}
              ref={closeButtonRef}
              type="button"
            >
              <StopIcon className="text-xl" />
            </button>
            <div
              className={clsx(
                "relative shrink-0 overflow-hidden px-5 py-5",
                swipeTouchAction,
                {
                  // single-ride overlay theme
                  "bg-[radial-gradient(circle_at_18%_12%,rgba(255,255,255,0.46)_0%,rgba(255,255,255,0.18)_22%,rgba(255,255,255,0)_42%),linear-gradient(135deg,#016f52_0%,#006f52_52%,#004d61_100%)] text-white":
                    !isMultiRideProduct && !isReservationAccount,
                  // multi-ride overlay theme
                  "bg-[radial-gradient(circle_at_78%_14%,rgba(255,255,255,0.58)_0%,rgba(255,255,255,0.24)_22%,rgba(255,255,255,0)_42%),linear-gradient(135deg,#f2b705_0%,#c98a00_58%,#7a5400_100%)] text-white":
                    isMultiRideProduct,
                  // reservation overlay theme
                  "bg-[radial-gradient(circle_at_58%_15%,rgba(255,255,255,0.34)_0%,rgba(255,255,255,0.12)_23%,rgba(255,255,255,0)_42%),linear-gradient(135deg,#00364a_0%,#00798b_100%)] text-white":
                    isReservationAccount,
                }
              )}
            >
              <div className="absolute -right-12 -top-12 h-36 w-36 rounded-full bg-white/10" />
              <div className="absolute -bottom-16 left-12 h-32 w-32 rounded-full bg-yellow-medium/20 blur-sm" />
              <div className="relative grid grid-cols-[3.5rem_1fr] items-center gap-x-3 gap-y-2">
                <div className="flex h-14 w-14 items-center justify-center rounded-2xl bg-white/12">
                  <img
                    alt=""
                    src={logo}
                    className="h-11 w-11 rounded-xl object-contain"
                  />
                </div>
                <p
                  className={clsx(
                    "text-sm font-extrabold uppercase tracking-[0.2em]",
                    {
                      // multi-ride brand text
                      "text-white": isMultiRideProduct,
                      // reservation brand text
                      "text-[#b8e4f0]": isReservationAccount,
                      // default brand text
                      "text-yellow-lightest":
                        !isMultiRideProduct && !isReservationAccount,
                    }
                  )}
                >
                  Ferry FYI
                </p>
                <span className="flex h-14 w-14 shrink-0 items-center justify-center rounded-2xl bg-white/12 text-white">
                  <WSDOTIcon className="h-9 w-9" aria-label="WSF" />
                </span>
                <div className="min-w-0">
                  {/* route chip */}
                  {ticketRouteName ? (
                    <p
                      className={clsx(
                        "mb-1 inline-flex max-w-full rounded-full px-2.5 py-1 text-2xs font-black uppercase tracking-[0.14em]",
                        {
                          // multi-ride route chip
                          "bg-white/20 text-white": isMultiRideProduct,
                          // default route chip
                          "bg-white/15 text-yellow-lightest":
                            !isMultiRideProduct && !isReservationAccount,
                        }
                      )}
                    >
                      <span className="truncate">{ticketRouteName}</span>
                    </p>
                  ) : null}
                  <h2
                    className={clsx(
                      "min-w-0 text-xl font-black leading-tight tracking-tight",
                      {
                        // reservation title theme
                        "text-[#b8e4f0]": isReservationAccount,
                      }
                    )}
                  >
                    {ticketTitle}
                  </h2>
                  {addedLabel ? (
                    <p className="mt-1 text-xs font-bold text-white/75">
                      {addedLabel}
                    </p>
                  ) : null}
                </div>
              </div>
            </div>

            <div
              ref={contentRef}
              className={clsx(
                "min-h-0 overflow-y-auto overscroll-contain px-5 py-5",
                swipeTouchAction
              )}
            >
              {/* barcode subtitle */}
              {isQrCode ? null : (
                <p className="mx-auto mb-4 max-w-xs break-all text-center text-sm font-bold text-gray-dark">
                  {ticketSubtitle}
                </p>
              )}

              {/* pass details */}
              {!automaticLookupFailed && passDetails.length > 0 ? (
                <div className="mb-3 flex flex-wrap justify-center gap-2">
                  {passDetails.map((detail) => (
                    <span
                      className={clsx(
                        "rounded-full px-3 py-1 text-sm font-bold",
                        PASS_DETAIL_CLASSES[detail.tone]
                      )}
                      key={detail.label}
                    >
                      {detail.label}
                    </span>
                  ))}
                </div>
              ) : null}

              <div className="rounded-3xl border border-[rgba(0,0,0,0.08)] bg-white p-4 shadow-inner">
                <div className="flex min-h-40 items-center justify-center rounded-2xl bg-white">
                  <div
                    ref={codeContainerRef}
                    className="flex w-full items-center justify-center"
                  />
                </div>
                {/* QR value */}
                {isQrCode ? (
                  <p className="mx-auto mt-3 max-w-xs break-all text-center font-mono text-sm font-bold tracking-wide text-gray-dark">
                    {ticketSubtitle}
                  </p>
                ) : null}
              </div>

              {/* put optional lookup guidance after the scannable ticket content */}
              {isRefreshing ? (
                <div
                  aria-live="polite"
                  className="mt-5 flex items-center justify-center gap-2 rounded-2xl border border-blue-medium bg-blue-lightest px-4 py-3 text-sm font-black text-blue-dark"
                  role="status"
                >
                  <SpinnerIcon className="animate-spin text-base" />
                  Refreshing ticket details…
                </div>
              ) : null}

              <ManualTicketLookup
                ticketId={ticket.type === "ticket" ? ticket.id : undefined}
                visible={automaticLookupFailed}
              />
            </div>

            {/* keep removal available while the ticket details scroll */}
            <div className="grid shrink-0 grid-cols-2 gap-3 border-t border-black/10 bg-white px-5 py-4">
              <button
                aria-label="Remove saved item"
                className={clsx(
                  "button button-danger-text focus-visible:ring-2 focus-visible:ring-red-dark focus-visible:ring-offset-2",
                  { "col-span-2": !canShare }
                )}
                onClick={deleteTicket}
                disabled={swipe.navigating || isDeleting}
                type="button"
              >
                <RemoveIcon aria-hidden="true" />
                Remove
              </button>
              {canShare && (
                <button
                  className="button button-primary"
                  onClick={shareTicket}
                  disabled={swipe.navigating || isDeleting}
                  type="button"
                >
                  <ShareIcon />
                  Share
                </button>
              )}
            </div>
          </div>
        </div>
        {/* keep refresh interaction local without swallowing empty backdrop taps */}
        {refreshControl ? (
          <div
            className="shrink-0"
            onClick={(event) => event.stopPropagation()}
          >
            {refreshControl}
          </div>
        ) : null}
      </div>
      {/* navigation stays on the backdrop while the ticket card slides independently */}
      {/* provide the same navigation without requiring a swipe or animation */}
      {hasNeighbors ? (
        <nav
          aria-label="Ticket navigation"
          className="flex w-full max-w-lg shrink-0 items-center justify-between gap-3 text-white"
          onClick={(event) => event.stopPropagation()}
        >
          <button
            aria-label="Previous ticket"
            aria-disabled={swipe.navigating || undefined}
            className="button button-glass button-icon-only focus-visible:ring-2 focus-visible:ring-white focus-visible:ring-offset-2 focus-visible:ring-offset-[#00202a]"
            disabled={!onPrevious || Boolean(confirmation) || isDeleting}
            onClick={() => swipe.navigate("previous")}
            ref={previousButtonRef}
            type="button"
          >
            <PreviousIcon aria-hidden="true" />
          </button>
          <div className="text-center text-xs font-semibold text-white/80">
            <p className="font-black text-white">
              Ticket {position} of {total}
            </p>
            <p>Swipe or click to switch tickets</p>
          </div>
          <button
            aria-label="Next ticket"
            aria-disabled={swipe.navigating || undefined}
            className="button button-glass button-icon-only focus-visible:ring-2 focus-visible:ring-white focus-visible:ring-offset-2 focus-visible:ring-offset-[#00202a]"
            disabled={!onNext || Boolean(confirmation) || isDeleting}
            onClick={() => swipe.navigate("next")}
            ref={nextButtonRef}
            type="button"
          >
            <NextIcon aria-hidden="true" />
          </button>
        </nav>
      ) : null}
      <ConfirmationDialog
        confirmation={confirmation}
        errorMessage={deleteError}
        isSubmitting={isDeleting}
        onCancel={cancelConfirmation}
        onConfirm={confirmAction}
      />
    </div>
  );
};
