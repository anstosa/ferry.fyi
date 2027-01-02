import "mapbox-gl/dist/mapbox-gl.css";

import clsx from "clsx";
import { AnimatePresence, motion } from "framer-motion";
import { DateTime } from "luxon";
import {
  LngLatBounds,
  Map as Mapbox,
  Marker,
  NavigationControl,
} from "mapbox-gl";
import React, {
  CSSProperties,
  MouseEvent,
  ReactElement,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { createRoot } from "react-dom/client";
import { useLocation, useNavigate } from "react-router-dom";
import type { Route } from "shared/contracts/routes";
import type { Schedule as ScheduleClass } from "shared/contracts/schedules";
import type { Terminal } from "shared/contracts/terminals";
import type { Vessel } from "shared/contracts/vessels";
import { isEmpty } from "shared/lib/arrays";
import { isNull } from "shared/lib/identity";

import { ExternalPillLink } from "~/components/ExternalPillLink";
import { FreshnessPill } from "~/components/FreshnessPill";
import { ReloadButton } from "~/components/ReloadButton";
import { Toast } from "~/components/Toast";
import { useGeo } from "~/lib/geo";
import { knotsToMph } from "~/lib/speed";
import { getPublicSsrSourceOutcome, usePublicSsrSnapshot } from "~/lib/ssrSeed";
import { getSlug, useTerminalList } from "~/lib/terminals";
import { useResolvedTheme } from "~/lib/theme";
import { getVesselRouteMatch } from "~/lib/vesselAssignments";
import {
  getCrossingProgress,
  getCrossingVesselOffset,
  getDockedVesselHeading,
  getDockedVesselOffset,
  getNearestDockLocation,
  normalizeVesselHeading,
  rotateVesselOffset,
} from "~/lib/vesselMapGeometry";
import { getMapSailingPath, getNextVesselSailing } from "~/lib/vesselMapLinks";
import {
  retargetVesselPlacement,
  sampleVesselPlacement,
  type VesselMarkerPlacement,
  type VesselPlacementTransition,
} from "~/lib/vesselMarkerMotion";
import { getVesselSnapshot, refreshVessels } from "~/lib/vessels";
import { useWindowSize } from "~/lib/window";
import AnchorIcon from "~/static/images/icons/solid/anchor.svg";
import CaretDownIcon from "~/static/images/icons/solid/caret-down.svg";
import CaretUpIcon from "~/static/images/icons/solid/caret-up.svg";
import UserLocationIcon from "~/static/images/icons/solid/location.svg";
import MapPinIcon from "~/static/images/icons/solid/map-marker.svg";
import WSDOTIcon from "~/static/images/icons/wsdot.svg";
import VesselIcon from "~/static/images/icons/wsf-ferry-overhead.svg";

import { Header } from "./Header";

const DEFAULT_TOP = 47;
const DEFAULT_LEFT = -121;
const DEFAULT_BOTTOM = 49;
const DEFAULT_RIGHT = -123;
const ABBREVIATION_BREAKPOINT = 350;
const VESSEL_REFRESH_MS = 60 * 1000;
const VESSEL_ANIMATION_MS = 1000;
const METERS_PER_NAUTICAL_MILE = 1852;
const MARKER_LABEL_FIT_PADDING = { bottom: 112, left: 96, right: 96, top: 112 };
const LABEL_PLACEMENTS = {
  above: "bottom-full left-1/2 mb-1 -translate-x-1/2",
  below: "top-full left-1/2 mt-1 -translate-x-1/2",
  left: "right-full top-1/2 mr-1 -translate-y-1/2",
  right: "left-full top-1/2 ml-1 -translate-y-1/2",
} as const;
// search farther from crowded markers before retaining a blocked label
const LABEL_GAPS = [4, 16, 28, 40, 52, 64];
// apply spacing along the label's placement axis
const LABEL_MARGIN_PROPERTIES = {
  above: "marginBottom",
  below: "marginTop",
  left: "marginRight",
  right: "marginLeft",
} as const;
// replace only label positioning classes
const LABEL_PLACEMENT_CLASSES = [
  ...new Set(
    Object.values(LABEL_PLACEMENTS).flatMap((value) => value.split(" "))
  ),
];
const MAP_LABEL_MARGIN = 4;
// reserve a touch target around the overhead hull
const VESSEL_MARKER_SIZE = 64;
const VESSEL_HULL_LENGTH = 60;
const VESSEL_MARKER_TRANSITION_MS = 900;
const EMPTY_TERMINALS: Terminal[] = [];
const EMPTY_VESSELS: Vessel[] = [];
const VESSEL_LABEL_HEIGHT = 16;
const VESSEL_LABEL_GAP = 4;
const VESSEL_LABEL_LAYOUT_INTERVAL_MS = 100;

function normalizePath(path: string): string {
  return path.replace(/\/+$/, "") || "/";
}

function normalizeMapQuery(search: string): string {
  const query = new URLSearchParams();
  [...new URLSearchParams(search)]
    .filter(([key]) => key === "date")
    .sort(([leftKey, leftValue], [rightKey, rightValue]) =>
      leftKey === rightKey
        ? leftValue.localeCompare(rightValue)
        : leftKey.localeCompare(rightKey)
    )
    .forEach(([key, value]) => query.append(key, value));
  return query.toString();
}

function snapshotTimestamp(
  source:
    | {
        observedAt: string;
        sourceUpdatedAt: string | null;
      }
    | undefined
): number | null {
  // document observation time cannot establish vessel source freshness
  if (!source?.sourceUpdatedAt) {
    return null;
  }
  const timestamp = Date.parse(source.sourceUpdatedAt);
  return Number.isFinite(timestamp) ? timestamp / 1000 : null;
}

interface Props {
  mate: Terminal | null;
  requestIdentity: string;
  schedule: ScheduleClass | null;
  setRoute: (target: string, mate?: string) => void;
  terminal: Terminal | null;
  time: DateTime;
  vesselIdentity: string;
  vessels: Vessel[];
}

interface MarkerLabelProps {
  ariaLabel?: string;
  icon: ReactElement;
  iconClassName: string;
  isSelected?: boolean;
  label: string | null;
  labelClassName?: string;
  labelElement?: HTMLElement;
  labelPlacement?: string;
  onClick?: () => void;
}

interface VesselMarkerIconProps {
  beam: string;
  directionRotation: number;
  hasHeading: boolean;
  heading: number;
  isAtDock: boolean;
  isSelected: boolean;
  length?: string;
  speed: number;
}

interface VesselMarkerStyle extends CSSProperties {
  "--vessel-hull-width": string;
  "--vessel-wind-duration": string;
  "--vessel-wind-length": string;
  "--vessel-wind-opacity": string;
}

interface VesselDetailsCardProps {
  arrivingTerminal: Terminal | null;
  cardRef: React.RefObject<HTMLElement | null>;
  departingTerminal: Terminal | null;
  nextSailingPath: string | null;
  nextSailingTime: number | null;
  onClose: () => void;
  time: DateTime;
  vessel: Vessel;
}

interface RenderedMarker {
  labelMarker?: Marker;
  marker: Marker;
  root: ReturnType<typeof createRoot>;
  vesselLabel?: VesselLabelLayout;
  vesselId?: string;
}

interface VesselLabelLayout {
  heading: number;
  hullWidth: number;
  labelHeight: number;
  side: 1 | -1;
}

interface RouteOption {
  mate: Terminal;
  route: Route;
  terminal: Terminal;
}

interface RouteDropdownProps {
  isOpen: boolean;
  onSelect: (event: MouseEvent, option: RouteOption) => void;
  options: RouteOption[];
  selectedLabel: string;
  setOpen: (state: boolean) => void;
}

type LocatedVessel = Vessel & { location: NonNullable<Vessel["location"]> };
type LocatedTerminal = Terminal & {
  location: NonNullable<Terminal["location"]>;
};
type LabelPlacement = keyof typeof LABEL_PLACEMENTS;

interface LabelRect {
  bottom: number;
  left: number;
  right: number;
  top: number;
}

interface LabelReservation {
  corners?: Array<[number, number]>;
  iconOwner?: Marker;
  rect: LabelRect;
}

const advanceVesselPosition = (vessel: Vessel): Vessel => {
  // keep docked vessels stationary even when the last speed is nonzero
  if (
    vessel.isAtDock ||
    !vessel.location ||
    vessel.heading === undefined ||
    vessel.speed <= 0
  ) {
    return vessel;
  }
  const distanceMeters =
    (vessel.speed * METERS_PER_NAUTICAL_MILE * VESSEL_ANIMATION_MS) / 3_600_000;
  const headingRadians = (vessel.heading * Math.PI) / 180;
  const latitudeRadians = (vessel.location.latitude * Math.PI) / 180;
  const latitudeDelta = (distanceMeters * Math.cos(headingRadians)) / 111_320;
  const longitudeDelta =
    (distanceMeters * Math.sin(headingRadians)) /
    (111_320 * Math.cos(latitudeRadians));
  return {
    ...vessel,
    location: {
      latitude: vessel.location.latitude + latitudeDelta,
      longitude: vessel.location.longitude + longitudeDelta,
    },
  };
};

const rectsOverlap = (left: LabelRect, right: LabelRect): boolean =>
  left.left < right.right &&
  left.right > right.left &&
  left.top < right.bottom &&
  left.bottom > right.top;

// retain the painted rectangle rather than its oversized diagonal bounds
const labelCorners = (
  rect: LabelRect,
  width = rect.right - rect.left,
  height = rect.bottom - rect.top,
  angle = 0
): Array<[number, number]> => {
  const radians = (angle * Math.PI) / 180;
  const cosine = Math.cos(radians);
  const sine = Math.sin(radians);
  const centerX = (rect.left + rect.right) / 2;
  const centerY = (rect.top + rect.bottom) / 2;
  return [
    [-width / 2, -height / 2],
    [width / 2, -height / 2],
    [width / 2, height / 2],
    [-width / 2, height / 2],
  ].map(([x, y]) => [
    centerX + x * cosine - y * sine,
    centerY + x * sine + y * cosine,
  ]);
};

// reject bounding-box corner contacts with the separating axis test
const reservationsOverlap = (
  left: LabelReservation,
  right: LabelReservation
): boolean => {
  // most distant labels need no polygon calculation
  if (!rectsOverlap(left.rect, right.rect)) {
    return false;
  }
  const first = left.corners ?? labelCorners(left.rect);
  const second = right.corners ?? labelCorners(right.rect);
  // each rectangle contributes its edge normals
  for (const polygon of [first, second]) {
    // a separating projection proves the painted rectangles do not meet
    for (let index = 0; index < polygon.length; index += 1) {
      const [x, y] = polygon[index];
      const next = polygon[(index + 1) % polygon.length];
      const axisX = y - next[1];
      const axisY = next[0] - x;
      const project = ([px, py]: [number, number]): number =>
        px * axisX + py * axisY;
      const firstProjection = first.map(project);
      const secondProjection = second.map(project);
      // touching edges leave the label clear
      if (
        Math.max(...firstProjection) <= Math.min(...secondProjection) ||
        Math.max(...secondProjection) <= Math.min(...firstProjection)
      ) {
        return false;
      }
    }
  }
  return true;
};

const isInsideMap = (rect: LabelRect, width: number, height: number): boolean =>
  rect.left >= MAP_LABEL_MARGIN &&
  rect.right <= width - MAP_LABEL_MARGIN &&
  rect.top >= MAP_LABEL_MARGIN &&
  rect.bottom <= height - MAP_LABEL_MARGIN;

// align text to the readable hull axis with only a perpendicular offset
const positionVesselLabel = (
  element: HTMLElement,
  { heading, hullWidth, labelHeight, side }: VesselLabelLayout
): void => {
  const angle = (normalizeVesselHeading(heading) % 180) - 90;
  const radians = (angle * Math.PI) / 180;
  const distance = ((hullWidth + labelHeight) / 2 + VESSEL_LABEL_GAP) * side;
  element.style.setProperty("--vessel-label-angle", `${angle}deg`);
  element.style.setProperty(
    "--vessel-label-x",
    `${-Math.sin(radians) * distance}px`
  );
  element.style.setProperty(
    "--vessel-label-y",
    `${Math.cos(radians) * distance}px`
  );
};

// reflow measured labels without recreating marker roots
const layoutMapMarkerLabels = (
  map: Mapbox,
  markers: RenderedMarker[]
): void => {
  const container = map.getContainer();
  const mapRect = container.getBoundingClientRect();
  const occupied: LabelReservation[] = [];
  // convert painted bounds to map coordinates
  const localRect = (rect: DOMRect, padding = 0): LabelRect => ({
    bottom: rect.bottom - mapRect.top + padding,
    left: rect.left - mapRect.left - padding,
    right: rect.right - mapRect.left + padding,
    top: rect.top - mapRect.top - padding,
  });
  // reserve painted icons, docked badges, and movement trails
  markers.forEach(({ marker }) => {
    marker
      .getElement()
      .querySelectorAll<SVGPathElement | HTMLElement>(
        "[data-map-marker-icon] svg path, .vessel-marker-anchor, .vessel-marker-wind-streak"
      )
      .forEach((icon) => {
        const rect = icon.getBoundingClientRect();
        // skip hidden or unmeasured geometry
        if (rect.width > 0 && rect.height > 0) {
          // cover the full streak scaling and eight-pixel drift plus its glow
          const padding = icon.classList.contains("vessel-marker-wind-streak")
            ? (Number.parseFloat(window.getComputedStyle(icon).width) || 0) /
                2 +
              10
            : 2;
          occupied.push({ iconOwner: marker, rect: localRect(rect, padding) });
        }
      });
  });
  // place terminal and user labels before fitting the separate ferry labels
  [
    ...markers.filter(({ vesselLabel }) => !vesselLabel),
    ...markers.filter(({ vesselLabel }) => vesselLabel),
  ].forEach(({ marker, labelMarker, vesselLabel }) => {
    const element = (labelMarker ?? marker).getElement();
    const label = element.querySelector<HTMLElement>("[data-map-marker-label]");
    // missing or unpainted label guard
    if (!label || label.getBoundingClientRect().width === 0) {
      return;
    }
    // keep ferry names centered along their hulls when trying either side
    if (vesselLabel) {
      vesselLabel.labelHeight = label.offsetHeight || VESSEL_LABEL_HEIGHT;
      // measure the unrotated text box around its transformed center
      const reservation = (): LabelReservation => {
        const rect = localRect(label.getBoundingClientRect());
        return {
          rect,
          corners: labelCorners(
            rect,
            label.offsetWidth || rect.right - rect.left,
            vesselLabel.labelHeight,
            (normalizeVesselHeading(vesselLabel.heading) % 180) - 90
          ),
        };
      };
      // switch sides to avoid collisions without increasing the hull gap
      for (const side of [1, -1] as const) {
        positionVesselLabel(element, { ...vesselLabel, side });
        const candidate = reservation();
        // prefer below whenever either fixed-distance position is clear
        if (
          isInsideMap(candidate.rect, mapRect.width, mapRect.height) &&
          !occupied.some(
            (item) =>
              item.iconOwner !== marker && reservationsOverlap(candidate, item)
          )
        ) {
          vesselLabel.side = side;
          occupied.push(candidate);
          return;
        }
      }
      // keep a centered name visible when every candidate is crowded
      positionVesselLabel(element, vesselLabel);
      occupied.push(reservation());
      return;
    }
    const placements = Object.keys(LABEL_PLACEMENTS) as LabelPlacement[];
    // retain a valid current placement first
    const preferred = placements.find((placement) =>
      LABEL_PLACEMENTS[placement]
        .split(" ")
        .every((className) => label.classList.contains(className))
    );
    const candidates = [
      ...(preferred ? [preferred] : []),
      ...placements.filter((placement) => placement !== preferred),
    ];
    const originalMargin = label.style.margin;
    // expand spacing only when the nearest positions are crowded
    for (const gap of LABEL_GAPS) {
      // try measured, unobstructed label positions
      for (const placement of candidates) {
        label.classList.remove(...LABEL_PLACEMENT_CLASSES);
        label.classList.add(...LABEL_PLACEMENTS[placement].split(" "));
        label.style.margin = "0";
        label.style[LABEL_MARGIN_PROPERTIES[placement]] = `${gap}px`;
        const rect = localRect(label.getBoundingClientRect());
        // keep labels clear of icons, trails, and prior labels
        if (
          isInsideMap(rect, mapRect.width, mapRect.height) &&
          !occupied.some((item) => reservationsOverlap({ rect }, item))
        ) {
          occupied.push({ rect });
          return;
        }
      }
    }
    // retain the original placement when all visible candidates are crowded
    label.classList.remove(...LABEL_PLACEMENT_CLASSES);
    label.classList.add(...LABEL_PLACEMENTS[preferred ?? "above"].split(" "));
    label.style.margin = originalMargin;
    occupied.push({ rect: localRect(label.getBoundingClientRect()) });
  });
};

// visible map focus offset
const getVesselFocusOffset = (
  mapElement: HTMLElement,
  cardElement: HTMLElement | null
): [number, number] => {
  // missing card guard
  if (!cardElement) {
    return [0, 0];
  }
  const mapRect = mapElement.getBoundingClientRect();
  const cardRect = cardElement.getBoundingClientRect();
  // non-overlapping card guard
  if (cardRect.top >= mapRect.bottom || cardRect.bottom <= mapRect.top) {
    return [0, 0];
  }
  const visibleBottom = Math.max(
    mapRect.top,
    Math.min(mapRect.bottom, cardRect.top)
  );
  const visibleCenter = (mapRect.top + visibleBottom) / 2;
  const mapCenter = (mapRect.top + mapRect.bottom) / 2;
  return [0, visibleCenter - mapCenter];
};

// optional vessel time label
const formatVesselTime = (timestamp?: number): string | null => {
  // missing timestamp guard
  if (
    typeof timestamp !== "number" ||
    !Number.isFinite(timestamp) ||
    timestamp <= 0
  ) {
    return null;
  }
  return DateTime.fromSeconds(timestamp).toFormat("h:mm a");
};

// relative vessel eta label
const formatEstimatedArrivalMinutes = (
  timestamp: number | undefined,
  time: DateTime
): string | null => {
  // missing timestamp guard
  if (
    typeof timestamp !== "number" ||
    !Number.isFinite(timestamp) ||
    timestamp <= 0
  ) {
    return null;
  }
  const minutes = Math.max(
    0,
    Math.round(DateTime.fromSeconds(timestamp).diff(time).as("minutes"))
  );
  return `${minutes} mins`;
};

// selected vessel details
const VesselDetailsCard = ({
  arrivingTerminal,
  cardRef,
  departingTerminal,
  nextSailingPath,
  nextSailingTime,
  onClose,
  time,
  vessel,
}: VesselDetailsCardProps): ReactElement => {
  const speedMph = Math.round(knotsToMph(vessel.speed));
  const etaLabel = vessel.isAtDock
    ? null
    : formatEstimatedArrivalMinutes(vessel.estimatedArrivalTime, time);
  const nextSailingLabel = formatVesselTime(nextSailingTime ?? undefined);
  let sailingLabel = vessel.info?.crossing ?? "Route unavailable";
  // destination-only sailing
  if (arrivingTerminal) {
    sailingLabel = `To ${arrivingTerminal.name}`;
  }
  // complete sailing route
  if (departingTerminal && arrivingTerminal) {
    sailingLabel = `${departingTerminal.name} → ${arrivingTerminal.name}`;
  }
  return (
    <aside
      aria-label={`${vessel.name} details`}
      className={clsx(
        "fixed bottom-[calc(4rem+var(--safe-area-inset-bottom)+0.75rem)] left-3 right-3 z-30",
        "mx-auto max-w-md overflow-hidden rounded-2xl border shadow-2xl",
        "border-gray-medium bg-white text-gray-darkest",
        "dark:border-gray-dark dark:bg-gray-darkest dark:text-white"
      )}
      ref={cardRef}
      role="region"
    >
      <header
        className={clsx(
          "grid grid-cols-[minmax(0,1fr)_auto] items-start gap-3 p-4",
          "bg-gradient-to-br from-blue-lightest via-white to-green-lightest",
          "dark:from-blue-darkest dark:via-gray-darkest dark:to-green-dark"
        )}
      >
        <div className="min-w-0">
          <p className="text-2xs font-black uppercase tracking-wide text-gray-dark dark:text-gray-light">
            Live vessel
          </p>
          <h2 className="mt-1 text-xl font-black leading-tight">
            {vessel.name}
          </h2>
          <p className="mt-1 text-sm font-semibold text-gray-dark dark:text-gray-light">
            {sailingLabel}
          </p>
        </div>
        <div className="flex flex-col items-end gap-2">
          <button
            aria-label={`Close ${vessel.name} details`}
            className="flex h-8 w-8 items-center justify-center rounded-full bg-black/10 text-xl font-bold transition hover:bg-black/20 dark:bg-white/10 dark:hover:bg-white/20"
            onClick={onClose}
            type="button"
          >
            ×
          </button>
          {/* wsf vessel page link */}
          {vessel.vesselWatchUrl && (
            <ExternalPillLink
              className="shrink-0 whitespace-nowrap"
              href={vessel.vesselWatchUrl}
            >
              WSF vessel page
            </ExternalPillLink>
          )}
        </div>
      </header>
      <dl className="grid grid-cols-3 gap-2 p-4 text-center">
        <div className="rounded-lg bg-darken-lowest p-2 dark:bg-white/10">
          <dt className="text-2xs font-bold uppercase tracking-wide text-gray-dark dark:text-gray-light">
            Status
          </dt>
          <dd className="mt-1 text-sm font-black">
            {vessel.isAtDock ? "Docked" : "Underway"}
          </dd>
        </div>
        <div className="rounded-lg bg-darken-lowest p-2 dark:bg-white/10">
          <dt className="text-2xs font-bold uppercase tracking-wide text-gray-dark dark:text-gray-light">
            Speed
          </dt>
          <dd className="mt-1 text-sm font-black">{speedMph} mph</dd>
        </div>
        <div className="rounded-lg bg-darken-lowest p-2 dark:bg-white/10">
          <dt className="text-2xs font-bold uppercase tracking-wide text-gray-dark dark:text-gray-light">
            {etaLabel ? "ETA" : "Destination"}
          </dt>
          <dd className="mt-1 truncate text-sm font-black">
            {etaLabel ?? arrivingTerminal?.name ?? "Unknown"}
          </dd>
        </div>
      </dl>
      <div className="grid gap-2 px-4 pb-4">
        {/* next sailing link */}
        {nextSailingPath && (
          <a
            className="w-full rounded-lg bg-green-dark px-3 py-2.5 text-center text-sm font-bold text-white shadow-sm transition hover:bg-green-medium dark:bg-green-light dark:text-green-dark"
            href={nextSailingPath}
          >
            Next sailing{nextSailingLabel ? ` · ${nextSailingLabel}` : ""}
          </a>
        )}
      </div>
    </aside>
  );
};

// route option label
const getRouteLabel = (route: Route): string => route.description;

// route option short label
const getRouteShortLabel = (route: Route): string => route.abbreviation;

// active route lookup
const getActiveRoute = (
  terminal: Terminal | null,
  mate: Terminal | null
): Route | null => {
  // missing route context guard
  if (!terminal || !mate) {
    return null;
  }
  return (
    Object.values(terminal.routes ?? {}).find(({ terminalIds }) => {
      // selected route match
      return terminalIds.includes(terminal.id) && terminalIds.includes(mate.id);
    }) ?? null
  );
};

// collect unique route choices
const getRouteOptions = (
  terminals: Terminal[],
  activeRouteId?: string
): RouteOption[] => {
  const terminalsById = Object.fromEntries(
    terminals.map((terminal) => {
      return [terminal.id, terminal];
    })
  );
  const routesById = new globalThis.Map<string, RouteOption>();
  // terminal route loop
  terminals.forEach((terminal) => {
    // route loop
    Object.values(terminal.routes ?? {}).forEach((route) => {
      // current route guard
      if (route.id === activeRouteId) {
        return;
      }
      // duplicate route guard
      if (routesById.has(route.id)) {
        return;
      }
      const routeTerminals = route.terminalIds
        .map((terminalId) => {
          return terminalsById[terminalId];
        })
        .filter((terminal): terminal is Terminal => Boolean(terminal));
      // incomplete route guard
      if (routeTerminals.length < 2) {
        return;
      }
      routesById.set(route.id, {
        mate: routeTerminals[1],
        route,
        terminal: routeTerminals[0],
      });
    });
  });
  return Array.from(routesById.values()).sort((left, right) => {
    // alphabetical route order
    return getRouteLabel(left.route).localeCompare(getRouteLabel(right.route));
  });
};

// route dropdown render
const RouteDropdown = ({
  isOpen,
  onSelect,
  options,
  selectedLabel,
  setOpen,
}: RouteDropdownProps): ReactElement => {
  const { width } = useWindowSize();
  const selectedShortLabel = selectedLabel
    .split(" / ")
    .map((part) => {
      return part.trim()[0];
    })
    .join("/");
  const selectedText =
    width > ABBREVIATION_BREAKPOINT ? selectedLabel : selectedShortLabel;
  // empty options guard
  if (isEmpty(options)) {
    return <span className="truncate">{selectedText}</span>;
  }
  return (
    <div className="relative min-w-0 cursor-pointer">
      <div
        className="flex min-w-0 items-center"
        onClick={() => setOpen(!isOpen)}
        aria-label="Expand Routes"
      >
        <span className="truncate">{selectedText}</span>
        <div
          className={clsx(
            "absolute top-full -mt-1 flex w-full justify-center",
            "text-lighten-medium"
          )}
        >
          {isOpen ? <CaretUpIcon /> : <CaretDownIcon />}
        </div>
      </div>
      {/* route menu backdrop */}
      {isOpen && (
        <div
          className="fixed top-0 left-0 h-screen w-screen cursor-default"
          onClick={() => setOpen(false)}
        />
      )}
      <AnimatePresence>
        {isOpen && (
          <motion.div
            className={clsx(
              "absolute top-full left-1/2 z-30 -translate-x-1/2",
              "max-h-[calc(100vh-4rem)] overflow-y-auto scrolling-touch",
              "bg-green-dark py-2 shadow-lg"
            )}
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: "auto", opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={{ duration: 0.2, ease: "easeInOut", type: "tween" }}
          >
            <ul>
              {options.map((option) => {
                const { route } = option;
                return (
                  <li key={route.id}>
                    <button
                      className={clsx(
                        "block w-full cursor-pointer whitespace-nowrap",
                        "py-2 px-8 text-left hover:bg-lighten-high"
                      )}
                      type="button"
                      onClick={(event) => onSelect(event, option)}
                    >
                      <span className="max-[350px]:hidden">
                        {getRouteLabel(route)}
                      </span>
                      <span className="hidden max-[350px]:inline">
                        {getRouteShortLabel(route)}
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
};

// marker label render
const renderMarkerLabel = ({
  ariaLabel,
  icon,
  iconClassName,
  isSelected = false,
  label,
  labelClassName,
  labelElement,
  labelPlacement,
  onClick,
}: MarkerLabelProps): ReactElement => {
  const labelContent = label && (
    <div
      className={
        labelElement
          ? "vessel-map-label pointer-events-auto"
          : clsx(
              "absolute z-10 border px-2 py-1 text-xs font-bold whitespace-nowrap shadow transform",
              labelClassName ??
                "rounded-full border-[rgba(1,111,82,0.18)] bg-day-normal-light text-gray-dark dark:border-[rgba(255,255,255,0.08)] dark:bg-night-normal-dark dark:text-[#e0f0f4]",
              labelPlacement
            )
      }
      data-map-marker-label=""
    >
      {label}
    </div>
  );
  const content = (
    <>
      <div className={iconClassName} data-map-marker-icon="">
        {icon}
      </div>
      {/* portal clicks still bubble to the interactive vessel button */}
      {labelElement ? createPortal(labelContent, labelElement) : labelContent}
    </>
  );
  // interactive marker guard
  if (onClick) {
    return (
      <button
        aria-label={ariaLabel}
        aria-pressed={isSelected}
        className="relative flex items-center justify-center border-0 bg-transparent p-0 text-inherit pointer-events-auto"
        data-map-marker=""
        onClick={onClick}
        type="button"
      >
        {content}
      </button>
    );
  }
  return (
    <div
      className="relative flex items-center justify-center pointer-events-auto"
      data-map-marker=""
    >
      {content}
    </div>
  );
};

// share the displayed beam between the hull and its label spacing
const getVesselHullWidth = (beam: string, length?: string): number => {
  const widthRatio = Number.parseFloat(beam) / Number.parseFloat(length ?? "");
  return Number.isFinite(widthRatio)
    ? Math.min(22, Math.max(12, VESSEL_HULL_LENGTH * widthRatio))
    : 18;
};

// speed-scaled vessel motion style
const getVesselMarkerStyle = (
  heading: number,
  speed: number,
  beam: string,
  length?: string
): VesselMarkerStyle => {
  const speedRatio = Math.min(Math.max(speed, 0) / 20, 1);
  return {
    "--vessel-hull-width": `${getVesselHullWidth(beam, length)}px`,
    "--vessel-wind-duration": `${(1.8 - speedRatio * 0.9).toFixed(2)}s`,
    "--vessel-wind-length": `${Math.round(6 + speedRatio * 14)}px`,
    "--vessel-wind-opacity": (0.18 + speedRatio * 0.32).toFixed(2),
    transform: `rotate(${heading - 45}deg)`,
  };
};

// vessel status marker
const VesselMarkerIcon = ({
  beam,
  directionRotation,
  hasHeading,
  heading,
  isAtDock,
  isSelected,
  length,
  speed,
}: VesselMarkerIconProps): ReactElement => {
  const isMoving = hasHeading && !isAtDock && speed > 0;
  // normalize compass headings
  const normalizedHeading = normalizeVesselHeading(heading);
  return (
    <span
      className="vessel-marker-visual"
      style={getVesselMarkerStyle(normalizedHeading, speed, beam, length)}
    >
      {/* mirror only eastbound movement streaks */}
      {isMoving && (
        <span
          aria-hidden="true"
          className={clsx(
            "vessel-marker-wind",
            normalizedHeading <= 180 && "vessel-marker-wind--east"
          )}
        >
          <span className="vessel-marker-wind-streak" />
          <span className="vessel-marker-wind-streak" />
          <span className="vessel-marker-wind-streak" />
        </span>
      )}
      {/* north-facing overhead hull shares the vessel's compass heading */}
      <span
        className={clsx(
          "vessel-marker-icon",
          isSelected && "vessel-marker-icon--selected"
        )}
        style={{ transform: "rotate(45deg)" }}
      >
        <VesselIcon aria-hidden="true" focusable="false" />
        {/* keep the status inside the hull and the docked anchor upright */}
        {(isAtDock || hasHeading) && (
          <span
            aria-hidden="true"
            className={clsx(
              "vessel-marker-status",
              isAtDock ? "vessel-marker-anchor" : "vessel-marker-direction"
            )}
            style={
              isAtDock
                ? { transform: `rotate(${-normalizedHeading}deg)` }
                : { transform: `rotate(${directionRotation}deg)` }
            }
          >
            {isAtDock ? (
              <AnchorIcon />
            ) : (
              <svg aria-hidden="true" focusable="false" viewBox="0 0 12 32">
                <path
                  d="M6 30V2M2 7L6 2L10 7"
                  fill="none"
                  stroke="currentColor"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  strokeWidth="1.5"
                />
              </svg>
            )}
          </span>
        )}
      </span>
    </span>
  );
};

// marker icon render
const renderMarkerIcon = (
  icon: ReactElement,
  marker: HTMLElement,
  existingRoot?: ReturnType<typeof createRoot>
): ReturnType<typeof createRoot> => {
  const root = existingRoot ?? createRoot(marker);
  root.render(icon);
  return root;
};

// remove rendered markers
const removeRenderedMarkers = (renderedMarkers: RenderedMarker[]): void => {
  // marker cleanup loop
  renderedMarkers.forEach(({ labelMarker, marker, root }) => {
    // Unmount before Mapbox detaches the marker element. Deferring this can
    // make React remove children from an element Mapbox already removed.
    root.unmount();
    labelMarker?.remove();
    marker.remove();
  });
};

// reject invalid gps before creating map markers
const hasVesselLocation = (vessel: Vessel): vessel is LocatedVessel =>
  Boolean(
    vessel.location &&
    Number.isFinite(vessel.location.latitude) &&
    Number.isFinite(vessel.location.longitude)
  );

// located terminal check
const hasTerminalLocation = (
  terminal: Terminal | null | undefined
): terminal is LocatedTerminal =>
  Boolean(
    terminal?.location &&
    Number.isFinite(terminal.location.latitude) &&
    Number.isFinite(terminal.location.longitude)
  );

// persistent vessel name
const getVesselLabel = (vessel: Vessel): string => vessel.name;

export const Map = ({
  mate,
  requestIdentity,
  schedule,
  setRoute,
  terminal,
  time,
  vesselIdentity,
  vessels,
}: Props): ReactElement => {
  const location = useLocation();
  const navigate = useNavigate();
  // focused vessel query
  const requestedVesselId = useMemo(
    () => new URLSearchParams(location.search).get("vessel"),
    [location.search]
  );
  const snapshot = usePublicSsrSnapshot();
  const terminalSlug = terminal ? getSlug(terminal.id) : undefined;
  const mateSlug = mate ? getSlug(mate.id) : undefined;
  const seededRoutePath = terminalSlug
    ? `/${terminalSlug}${
        snapshot?.routeParams.mateSlug
          ? `/${snapshot.routeParams.mateSlug}`
          : ""
      }/map`
    : undefined;
  const hasMatchingSeedRoute =
    terminalSlug !== undefined &&
    snapshot !== undefined &&
    normalizePath(location.pathname) === seededRoutePath &&
    snapshot.routeParams.terminalSlug === terminalSlug &&
    (!snapshot.routeParams.mateSlug ||
      snapshot.routeParams.mateSlug === mateSlug) &&
    normalizeMapQuery(location.search) ===
      normalizeMapQuery(
        new URLSearchParams(snapshot.normalizedUrl.query).toString()
      ) &&
    snapshot.routeId ===
      (snapshot.routeParams.mateSlug ? "mate-map" : "terminal-map");
  const seededVesselsOutcome = hasMatchingSeedRoute
    ? getPublicSsrSourceOutcome(snapshot, "vessels")
    : undefined;
  const seededVessels = useMemo(
    () =>
      seededVesselsOutcome?.outcome === "value" ||
      seededVesselsOutcome?.outcome === "empty" ||
      seededVesselsOutcome?.outcome === "stale-usable"
        ? ([...seededVesselsOutcome.value] as Vessel[])
        : undefined,
    [seededVesselsOutcome]
  );
  const routeKey = requestIdentity;
  const hasLiveVesselAssignments = vesselIdentity !== "";
  // partial directional schedules cannot erase usable matching seed positions
  const assignedVessels = useMemo(() => {
    const assignments = new globalThis.Map<string, Vessel>(
      (seededVessels ?? EMPTY_VESSELS).map((vessel) => [vessel.id, vessel])
    );
    // prefer current assignments when they supply usable coordinates
    for (const vessel of hasLiveVesselAssignments ? vessels : EMPTY_VESSELS) {
      // keep a located seed when the assignment has not acquired gps yet
      if (hasVesselLocation(vessel) || !assignments.has(vessel.id)) {
        assignments.set(vessel.id, vessel);
      }
    }
    return [...assignments.values()];
  }, [hasLiveVesselAssignments, seededVessels, vessels]);
  const seededSourceUpdatedAt = snapshotTimestamp(seededVesselsOutcome);
  const activeRoute = getActiveRoute(terminal, mate);
  const routeTerminalIds = activeRoute?.terminalIds;
  const terminalId = terminal?.id;
  const mateId = mate?.id;
  // use the complete route topology even on a directional map url
  const routeTerminals = useMemo(
    () => new Set(routeTerminalIds ?? [terminalId ?? "", mateId ?? ""]),
    [routeTerminalIds, terminalId, mateId]
  );
  const routeTerminalsRef = useRef(routeTerminals);
  routeTerminalsRef.current = routeTerminals;
  const mapRef = useRef<HTMLDivElement>(null);
  const vesselCardRef = useRef<HTMLElement>(null);
  const activeMapRef = useRef<Mapbox | null>(null);
  const markersRef = useRef<RenderedMarker[]>([]);
  const vesselMotionRef = useRef({
    routeKey,
    transitions: new globalThis.Map<string, VesselPlacementTransition>(),
  });
  // never carry a previous route's motion into a new crossing or ferry day
  if (vesselMotionRef.current.routeKey !== routeKey) {
    vesselMotionRef.current = {
      routeKey,
      transitions: new globalThis.Map<string, VesselPlacementTransition>(),
    };
  }
  const lastFittedVesselsRef = useRef<Vessel[] | null>(null);
  const lastFittedTerminalsRef = useRef<string | null>(null);
  const lastFocusedVesselRef = useRef<{
    latitude: number;
    longitude: number;
    map: Mapbox;
    routeKey: string;
    vesselId: string;
  } | null>(null);
  const activeRouteScope = useRef({ routeKey });
  // a visit gets its own scope even when returning to the same route
  if (activeRouteScope.current.routeKey !== routeKey) {
    activeRouteScope.current = { routeKey };
  }
  const routeScope = activeRouteScope.current;
  const vesselRefreshRef = useRef<{
    scope: typeof routeScope;
    promise: Promise<void>;
  } | null>(null);
  const [fleetSnapshot, setFleetSnapshot] = useState<
    | (Awaited<ReturnType<typeof getVesselSnapshot>> & {
        scope: typeof routeScope;
        excludedVesselIds: Set<string>;
      })
    | null
  >(null);
  const currentFleet =
    fleetSnapshot?.scope === routeScope ? fleetSnapshot : null;
  // discover in-service boats without waiting for the directional schedule
  const routeFleet = useMemo(() => {
    const allVessels = currentFleet?.vessels ?? EMPTY_VESSELS;
    const discovered = allVessels.filter(
      (vessel) =>
        vessel.inService &&
        hasVesselLocation(vessel) &&
        getVesselRouteMatch(vessel, routeTerminals) === true
    );
    return {
      byId: new globalThis.Map(allVessels.map((vessel) => [vessel.id, vessel])),
      discovered,
      discoveredIds: new Set(discovered.map(({ id }) => id)),
    };
  }, [currentFleet, routeTerminals]);
  // supplement uncertain fleet records with known schedule or seed assignments
  const { sourceUpdatedAt, vessels: displayedVessels } = useMemo(() => {
    const supplemental: Vessel[] = [];
    let hasFleetPosition = routeFleet.discovered.length > 0;
    let hasFallbackPosition = false;
    let hasUnknownFallbackSource = false;
    // keep assignments that are not already confirmed in the fleet
    for (const assigned of assignedVessels) {
      // use the fleet copy of each discovered boat
      if (routeFleet.discoveredIds.has(assigned.id)) {
        continue;
      }
      const live = routeFleet.byId.get(assigned.id);
      const liveMatch = live && getVesselRouteMatch(live, routeTerminals);
      const assignedMatch = getVesselRouteMatch(assigned, routeTerminals);
      // trust known current endpoints over older assignments
      if (
        liveMatch === false ||
        currentFleet?.excludedVesselIds.has(assigned.id)
      ) {
        continue;
      }
      // use current gps even when service metadata is incomplete
      if (
        live &&
        hasVesselLocation(live) &&
        (liveMatch === true || assignedMatch !== false)
      ) {
        supplemental.push(live);
        hasFleetPosition = true;
      } else if (assignedMatch !== false) {
        // retain the last known position when the fleet omits it
        supplemental.push(assigned);
        hasFallbackPosition ||= hasVesselLocation(assigned);
        // only the original seed carries a proven fallback timestamp
        if (hasVesselLocation(assigned) && !seededVessels?.includes(assigned)) {
          hasUnknownFallbackSource = true;
        }
      }
    }
    let sourceUpdatedAt =
      hasFallbackPosition && !hasUnknownFallbackSource
        ? seededSourceUpdatedAt
        : null;
    // avoid attributing older fallback positions to the latest fleet update
    if (hasFleetPosition && !hasFallbackPosition) {
      sourceUpdatedAt = currentFleet?.sourceUpdatedAt ?? null;
    } else if (hasFleetPosition) {
      const fleetSourceUpdatedAt = currentFleet?.sourceUpdatedAt ?? null;
      // mixed positions use the oldest proven source observation
      sourceUpdatedAt =
        sourceUpdatedAt !== null && fleetSourceUpdatedAt !== null
          ? Math.min(sourceUpdatedAt, fleetSourceUpdatedAt)
          : null;
    }
    return {
      sourceUpdatedAt,
      vessels:
        supplemental.length === 0
          ? routeFleet.discovered
          : [...routeFleet.discovered, ...supplemental],
    };
  }, [
    assignedVessels,
    currentFleet,
    hasLiveVesselAssignments,
    routeFleet,
    routeTerminals,
    seededSourceUpdatedAt,
    seededVessels,
  ]);
  const [animatedVessels, setAnimatedVessels] = useState(displayedVessels);
  const [isReloading, setReloading] = useState(false);
  const [refreshError, setRefreshError] = useState(false);
  const [map, setMap] = useState<Mapbox | null>(null);
  const [isRouteOpen, setRouteOpen] = useState<boolean>(false);
  const theme = useResolvedTheme();
  const [userLocation] = useGeo();
  const loadedTerminals = useTerminalList();
  const terminals =
    loadedTerminals.length > 0 ? loadedTerminals : EMPTY_TERMINALS;
  const routeOptions = getRouteOptions(terminals, activeRoute?.id);
  const routeLabel =
    activeRoute?.description ??
    (terminal && mate ? `${terminal.name} / ${mate.name}` : "Route");
  // selected vessel lookup
  const selectedVessel = useMemo(
    () =>
      displayedVessels.find(({ id }) => {
        // selected id match
        return id === requestedVesselId;
      }) ?? null,
    [displayedVessels, requestedVesselId]
  );
  const knownTerminals = [
    terminal,
    mate,
    ...(terminal?.mates ?? []),
    ...terminals,
  ].filter((item): item is Terminal => {
    // loaded terminal guard
    return Boolean(item);
  });
  // move the geographic anchor from the departure end to the arrival end
  const getVesselTargetPlacement = (
    vessel: LocatedVessel
  ): VesselMarkerPlacement => {
    const departure = knownTerminals.find(
      (target) =>
        target.id === String(vessel.departingTerminalId) &&
        hasTerminalLocation(target)
    );
    const arrival = knownTerminals.find(
      (target) =>
        target.id === String(vessel.arrivingTerminalId) &&
        hasTerminalLocation(target)
    );
    const dock = vessel.isAtDock
      ? getNearestDockLocation(
          vessel.location,
          departure?.location,
          arrival?.location
        )
      : undefined;
    const heading = dock
      ? getDockedVesselHeading(vessel.heading, vessel.location, dock)
      : normalizeVesselHeading(vessel.heading);
    return {
      heading,
      location: dock ?? vessel.location,
      offset:
        vessel.isAtDock === true
          ? getDockedVesselOffset(heading, VESSEL_HULL_LENGTH / 2)
          : getCrossingVesselOffset(
              heading,
              getCrossingProgress(
                vessel.location,
                departure?.location,
                arrival?.location
              ),
              VESSEL_HULL_LENGTH / 2
            ),
    };
  };
  // respect reduced motion without changing the route's geometric anchor
  const getVesselMotionDuration = (): number =>
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches
      ? 0
      : VESSEL_MARKER_TRANSITION_MS;
  // reuse the current interpolated placement when react rebuilds marker roots
  const getVesselPlacement = (vessel: LocatedVessel, now = Date.now()) => {
    const { transitions } = vesselMotionRef.current;
    let transition = transitions.get(vessel.id);
    // new boats appear directly at their first known position
    if (!transition) {
      transition = retargetVesselPlacement(
        undefined,
        getVesselTargetPlacement(vessel),
        now,
        getVesselMotionDuration()
      );
      transitions.set(vessel.id, transition);
    }
    const { placement, isAnimating } = sampleVesselPlacement(
      transition,
      now,
      getVesselMotionDuration()
    );
    const bearing = map?.getBearing() ?? 0;
    const courseDifference = normalizeVesselHeading(
      normalizeVesselHeading(vessel.heading) - placement.heading
    );
    return {
      directionRotation:
        courseDifference > 90 && courseDifference < 270 ? 180 : 0,
      heading: normalizeVesselHeading(placement.heading - bearing),
      location: placement.location,
      offset: rotateVesselOffset(placement.offset, bearing),
      isAnimating,
    };
  };
  const departingTerminal = selectedVessel?.departingTerminalId
    ? (knownTerminals.find(({ id }) => {
        // departing terminal match
        return id === String(selectedVessel.departingTerminalId);
      }) ?? null)
    : null;
  const arrivingTerminal = selectedVessel?.arrivingTerminalId
    ? (knownTerminals.find(({ id }) => {
        // arriving terminal match
        return id === String(selectedVessel.arrivingTerminalId);
      }) ?? null)
    : null;
  const nextSailing = selectedVessel
    ? getNextVesselSailing(schedule, selectedVessel.id, time.toSeconds())
    : null;
  const nextSailingPath =
    schedule && nextSailing
      ? getMapSailingPath({
          mapPathname: location.pathname,
          sailing: nextSailing,
          schedule,
          tab: "vessel",
        })
      : null;

  // permalink vessel selection
  const selectVessel = (vesselId: string | null): void => {
    const query = new URLSearchParams(location.search);
    // selected vessel query
    if (vesselId) {
      query.set("vessel", vesselId);
    } else {
      query.delete("vessel");
    }
    const search = query.toString();
    navigate({
      pathname: location.pathname,
      search: search ? `?${search}` : "",
    });
  };

  // Confirmed API positions replace any client-side prediction.
  useEffect(() => setAnimatedVessels(displayedVessels), [displayedVessels]);

  useEffect(() => {
    const interval = window.setInterval(() => {
      setAnimatedVessels((current) => current.map(advanceVesselPosition));
    }, VESSEL_ANIMATION_MS);
    return () => window.clearInterval(interval);
  }, []);

  // share a request only within the current route visit
  const loadVessels = (
    loadSnapshot: () => ReturnType<typeof getVesselSnapshot>
  ): Promise<void> => {
    const scope = activeRouteScope.current;
    // repeated polls keep the current request in flight
    if (vesselRefreshRef.current?.scope === scope) {
      return vesselRefreshRef.current.promise;
    }
    setReloading(true);
    setRefreshError(false);
    const refresh = (async (): Promise<void> => {
      try {
        const refreshed = await loadSnapshot();
        // ignore responses from prior route visits
        if (activeRouteScope.current === scope) {
          setFleetSnapshot((current) => {
            const excludedVesselIds = new Set(
              current?.scope === scope ? current.excludedVesselIds : []
            );
            // retire disproven assignments until live endpoints confirm a return
            for (const vessel of refreshed.vessels) {
              const match = getVesselRouteMatch(
                vessel,
                routeTerminalsRef.current
              );
              // later uncertainty cannot restore an obsolete route assignment
              if (match === false) {
                excludedVesselIds.add(vessel.id);
              } else if (match === true) {
                excludedVesselIds.delete(vessel.id);
              }
            }
            return { ...refreshed, scope, excludedVesselIds };
          });
        }
      } catch (error) {
        // show failures for the current visit only
        if (activeRouteScope.current === scope) {
          setRefreshError(true);
        }
        throw error;
      } finally {
        // leave the newer route's loading status alone
        if (activeRouteScope.current === scope) {
          setReloading(false);
        }
      }
    })();
    vesselRefreshRef.current = { scope, promise: refresh };
    // release this request without clearing a newer one
    const clearRefresh = (): void => {
      // a route change may have started a different request
      if (vesselRefreshRef.current?.promise === refresh) {
        vesselRefreshRef.current = null;
      }
    };
    refresh.then(clearRefresh, clearRefresh);
    return refresh;
  };
  const pollVessels = (): Promise<void> =>
    loadVessels(() =>
      getVesselSnapshot({ maxAgeMs: VESSEL_REFRESH_MS - 5000 })
    );
  const forceRefreshVessels = (): Promise<void> => loadVessels(refreshVessels);

  useEffect(() => {
    const refreshVisibleVessels = (): void => {
      if (document.visibilityState === "visible") {
        pollVessels().catch(console.error);
      }
    };
    refreshVisibleVessels();
    const interval = window.setInterval(() => {
      refreshVisibleVessels();
    }, VESSEL_REFRESH_MS);
    const handleVisibilityChange = (): void => {
      refreshVisibleVessels();
    };
    document.addEventListener("visibilitychange", handleVisibilityChange);
    return () => {
      window.clearInterval(interval);
      document.removeEventListener("visibilitychange", handleVisibilityChange);
    };
  }, [routeKey]);

  const updateMarkers = (): void => {
    // default coords based on Puget Sound
    let top: number = DEFAULT_TOP;
    let left: number = DEFAULT_LEFT;
    let bottom: number = DEFAULT_BOTTOM;
    let right: number = DEFAULT_RIGHT;

    const maybeUpdateBounds = ({
      lon,
      lat,
    }: {
      lon: number;
      lat: number;
    }): void => {
      // top edge
      if (lat > top) {
        top = lat;
      }
      // left edge
      if (lon < left) {
        left = lon;
      }
      // bottom edge
      if (lat < bottom) {
        bottom = lat;
      }
      // right edge
      if (lon > right) {
        right = lon;
      }
    };

    const newMarkers: RenderedMarker[] = [];

    // map readiness guard
    if (
      !map ||
      map !== activeMapRef.current ||
      !hasTerminalLocation(terminal) ||
      !hasTerminalLocation(mate)
    ) {
      return;
    }

    const locatedVessels = displayedVessels.filter(hasVesselLocation);
    const currentVesselIds = new Set(locatedVessels.map(({ id }) => id));
    const retainedVessels = new globalThis.Map(
      markersRef.current
        .filter(({ vesselId }) => vesselId && currentVesselIds.has(vesselId))
        .map((rendered) => [rendered.vesselId, rendered])
    );
    // retain ferry roots so data updates cannot flash or reset their anchor
    if (!isEmpty(markersRef.current)) {
      removeRenderedMarkers(
        markersRef.current.filter(
          ({ vesselId }) => !vesselId || !currentVesselIds.has(vesselId)
        )
      );
      markersRef.current = [];
    }

    // add terminal markers
    const routePins = new globalThis.Map<string, LocatedTerminal>();
    // compact nested mates resolve through the selected mate or directory
    for (const id of routeTerminalIds ?? [
      terminal.id,
      mate.id,
      ...(terminal.mates ?? []).map((target) => target.id),
    ]) {
      const located = knownTerminals.find(
        (target) => target.id === id && hasTerminalLocation(target)
      );
      // skip unresolved identities and deduplicate the selected mate
      if (hasTerminalLocation(located)) {
        routePins.set(located.id, located);
      }
    }
    const locatedTerminals = [...routePins.values()];
    const terminalBoundsIdentity = locatedTerminals
      .map(({ id, location }) =>
        [id, location.latitude, location.longitude].join(":")
      )
      .join("|");
    newMarkers.push(
      ...locatedTerminals.map((targetTerminal) => {
        const marker = document.createElement("div");
        // layer pins and their labels over ferry hulls and under map controls
        marker.style.zIndex = "1";
        const lngLat = {
          lon: targetTerminal.location.longitude,
          lat: targetTerminal.location.latitude,
        };
        maybeUpdateBounds(lngLat);
        const root = renderMarkerIcon(
          renderMarkerLabel({
            icon: <MapPinIcon />,
            iconClassName: "text-3xl text-green-dark drop-shadow",
            label: targetTerminal.name,
            labelClassName:
              "rounded-none border-green-dark bg-green-dark text-white",
            labelPlacement: LABEL_PLACEMENTS.below,
          }),
          marker
        );
        return {
          marker: new Marker({ anchor: "bottom", element: marker })
            .setLngLat(lngLat)
            .addTo(map),
          root,
        };
      })
    );

    // add vessel markers
    newMarkers.push(
      ...locatedVessels.map((vessel) => {
        const existing = retainedVessels.get(vessel.id);
        const marker =
          existing?.marker.getElement() ?? document.createElement("div");
        // exclude the overflowing label from marker anchoring
        marker.style.height = `${VESSEL_MARKER_SIZE}px`;
        marker.style.width = `${VESSEL_MARKER_SIZE}px`;
        marker.style.zIndex = "0";
        // place the label above every hull while sharing the vessel's footprint
        const labelElement =
          existing?.labelMarker?.getElement() ?? document.createElement("div");
        labelElement.style.height = marker.style.height;
        labelElement.style.width = marker.style.width;
        labelElement.style.zIndex = "1";
        labelElement.style.pointerEvents = "none";
        labelElement.setAttribute("aria-hidden", "true");
        const isSelected = vessel.id === requestedVesselId;
        const { directionRotation, heading, location, offset } =
          getVesselPlacement(vessel);
        const vesselLabel: VesselLabelLayout = {
          heading,
          hullWidth: getVesselHullWidth(vessel.beam, vessel.length),
          labelHeight:
            existing?.vesselLabel?.labelHeight ?? VESSEL_LABEL_HEIGHT,
          side: existing?.vesselLabel?.side ?? 1,
        };
        positionVesselLabel(labelElement, vesselLabel);
        const lngLat = {
          lon: location.longitude,
          lat: location.latitude,
        };
        const label = getVesselLabel(vessel);
        const targetLocation = getVesselTargetPlacement(vessel).location;
        maybeUpdateBounds({
          lon: targetLocation.longitude,
          lat: targetLocation.latitude,
        });
        const root = renderMarkerIcon(
          renderMarkerLabel({
            ariaLabel: `Open ${vessel.name} vessel details`,
            icon: (
              <VesselMarkerIcon
                beam={vessel.beam}
                directionRotation={directionRotation}
                hasHeading={
                  typeof vessel.heading === "number" &&
                  Number.isFinite(vessel.heading)
                }
                heading={heading}
                isAtDock={vessel.isAtDock === true}
                isSelected={isSelected}
                length={vessel.length}
                speed={vessel.speed}
              />
            ),
            // retain the ordinary shadow only on unselected boats
            iconClassName: clsx(
              "text-3xl",
              !isSelected && "drop-shadow",
              vessel.isAtDock
                ? "text-gray-dark dark:text-gray-light"
                : "text-countdown"
            ),
            isSelected,
            label,
            labelElement,
            onClick: () => {
              // permalink vessel marker
              selectVessel(vessel.id);
            },
          }),
          marker,
          existing?.root
        );
        return {
          labelMarker: (
            existing?.labelMarker ??
            new Marker({
              anchor: "center",
              element: labelElement,
              offset,
            })
          )
            .setLngLat(lngLat)
            .setOffset(offset)
            .addTo(map),
          marker: (
            existing?.marker ??
            new Marker({ anchor: "center", element: marker, offset })
          )
            .setLngLat(lngLat)
            .setOffset(offset)
            .addTo(map),
          root,
          vesselId: vessel.id,
          vesselLabel,
        };
      })
    );

    // user location marker
    if (userLocation) {
      const marker = document.createElement("div");
      marker.style.zIndex = "1";
      const lngLat = {
        lon: userLocation.longitude,
        lat: userLocation.latitude,
      };
      const root = renderMarkerIcon(
        renderMarkerLabel({
          icon: <UserLocationIcon />,
          iconClassName: "text-2xl text-blue-dark drop-shadow",
          label: "You",
          labelPlacement: LABEL_PLACEMENTS.above,
        }),
        marker
      );
      newMarkers.push({
        marker: new Marker({ anchor: "center", element: marker })
          .setLngLat(lngLat)
          .addTo(map),
        root,
      });
    }

    markersRef.current = newMarkers;

    // fit the route without a located vessel focus
    if (
      !selectedVessel?.location &&
      (lastFittedVesselsRef.current !== displayedVessels ||
        lastFittedTerminalsRef.current !== terminalBoundsIdentity)
    ) {
      map.fitBounds(
        new LngLatBounds({ lat: bottom, lon: left }, { lat: top, lon: right }),
        { padding: MARKER_LABEL_FIT_PADDING }
      );
      lastFittedVesselsRef.current = displayedVessels;
      lastFittedTerminalsRef.current = terminalBoundsIdentity;
    }
  };

  // update markers when anything changes
  useEffect(updateMarkers, [
    map,
    displayedVessels,
    terminal,
    mate,
    requestedVesselId,
    userLocation,
    terminals,
  ]);

  // reflow labels after camera motion and newly rendered markers
  useEffect(() => {
    // map readiness guard
    if (!map) {
      return;
    }
    let frame: number | null = null;
    // coalesce camera layout requests
    const scheduleLayout = (): void => {
      // pending layout guard
      if (frame !== null) {
        return;
      }
      frame = window.requestAnimationFrame(() => {
        frame = null;
        // obsolete map guard
        if (activeMapRef.current === map) {
          layoutMapMarkerLabels(map, markersRef.current);
        }
      });
    };
    map.on("moveend", scheduleLayout);
    map.on("resize", scheduleLayout);
    scheduleLayout();
    // remove only this map's layout listeners
    return () => {
      map.off("moveend", scheduleLayout);
      map.off("resize", scheduleLayout);
      // cancel unfinished layout
      if (frame !== null) {
        window.cancelAnimationFrame(frame);
      }
    };
  }, [map, displayedVessels, terminal, mate, requestedVesselId, userLocation]);

  // follow the selected vessel position
  useEffect(() => {
    // clear closed vessel focus
    if (!requestedVesselId) {
      lastFocusedVesselRef.current = null;
      return;
    }
    // map readiness guard
    if (!map) {
      return;
    }
    const focusedVessel = animatedVessels.find(({ id }) => {
      // focused id match
      return id === requestedVesselId;
    });
    // vessel location guard
    if (!focusedVessel || !hasVesselLocation(focusedVessel)) {
      return;
    }
    const anchor = getVesselTargetPlacement(focusedVessel).location;
    const previousFocus = lastFocusedVesselRef.current;
    // distinguish initial focus from following
    const isContinuingFocus =
      previousFocus?.map === map &&
      previousFocus.routeKey === routeKey &&
      previousFocus.vesselId === requestedVesselId;
    // duplicate focus guard
    if (
      isContinuingFocus &&
      previousFocus.latitude === anchor.latitude &&
      previousFocus.longitude === anchor.longitude
    ) {
      return;
    }
    const center: [number, number] = [anchor.longitude, anchor.latitude];
    // shared camera destination
    const focus = {
      center,
      duration: 800,
      offset: getVesselFocusOffset(map.getContainer(), vesselCardRef.current),
    };
    // preserve user zoom while following
    if (isContinuingFocus) {
      map.easeTo(focus);
    } else {
      map.easeTo({ ...focus, zoom: 12 });
    }
    lastFocusedVesselRef.current = {
      latitude: anchor.latitude,
      longitude: anchor.longitude,
      map,
      routeKey,
      vesselId: requestedVesselId,
    };
  }, [
    animatedVessels,
    map,
    requestedVesselId,
    routeKey,
    terminal,
    mate,
    terminals,
  ]);

  // move existing markers and labels without replacing their roots
  useEffect(() => {
    // map readiness guard
    if (!map) {
      return;
    }
    const { transitions } = vesselMotionRef.current;
    const now = Date.now();
    const duration = getVesselMotionDuration();
    const currentIds = new Set(animatedVessels.map(({ id }) => id));
    // discard boats that are no longer assigned to this route
    transitions.forEach((_, id) => {
      if (!currentIds.has(id)) {
        transitions.delete(id);
      }
    });
    // start each correction from the position already visible on screen
    animatedVessels.filter(hasVesselLocation).forEach((vessel) => {
      transitions.set(
        vessel.id,
        retargetVesselPlacement(
          transitions.get(vessel.id),
          getVesselTargetPlacement(vessel),
          now,
          duration
        )
      );
    });
    let frame: number | null = null;
    let lastLabelLayoutAt = -Infinity;
    // keep hulls, status symbols, and end offsets aligned during map rotation
    const updateVesselPositions = (): boolean => {
      // obsolete maps and routes must not continue a previous animation
      if (
        activeMapRef.current !== map ||
        activeRouteScope.current !== routeScope
      ) {
        return false;
      }
      const frameTime = Date.now();
      let isAnimating = false;
      animatedVessels.filter(hasVesselLocation).forEach((vessel) => {
        const {
          directionRotation,
          heading,
          location,
          offset,
          isAnimating: vesselIsAnimating,
        } = getVesselPlacement(vessel, frameTime);
        isAnimating = isAnimating || vesselIsAnimating;
        const rendered = markersRef.current.find(
          ({ vesselId }) => vesselId === vessel.id
        );
        // skip boats whose markers have not mounted yet
        if (!rendered) {
          return;
        }
        const lngLat = { lng: location.longitude, lat: location.latitude };
        rendered.marker.setLngLat(lngLat).setOffset(offset);
        // preserve the current label side while rotating and moving with the hull
        if (rendered.labelMarker && rendered.vesselLabel) {
          rendered.labelMarker.setLngLat(lngLat).setOffset(offset);
          rendered.vesselLabel.heading = heading;
          positionVesselLabel(
            rendered.labelMarker.getElement(),
            rendered.vesselLabel
          );
        }
        const element = rendered.marker.getElement();
        const visual = element.querySelector<HTMLElement>(
          ".vessel-marker-visual"
        );
        const anchor = element.querySelector<HTMLElement>(
          ".vessel-marker-anchor"
        );
        const direction = element.querySelector<HTMLElement>(
          ".vessel-marker-direction"
        );
        // independent react roots may still be committing their first render
        if (visual) {
          visual.style.transform = `rotate(${heading - 45}deg)`;
        }
        // keep the docked status readable at every map bearing
        if (anchor) {
          anchor.style.transform = `rotate(${-heading}deg)`;
        }
        // keep the arrow on the traveling end of the symmetric hull
        if (direction) {
          direction.style.transform = `rotate(${directionRotation}deg)`;
        }
      });
      return isAnimating;
    };
    // render smooth motion without delaying camera gestures
    const drawFrame = (): void => {
      frame = null;
      const isAnimating = updateVesselPositions();
      const now = Date.now();
      // recheck collisions during motion without measuring the labels every frame
      if (
        activeMapRef.current === map &&
        activeRouteScope.current === routeScope &&
        (!isAnimating ||
          now - lastLabelLayoutAt >= VESSEL_LABEL_LAYOUT_INTERVAL_MS)
      ) {
        layoutMapMarkerLabels(map, markersRef.current);
        lastLabelLayoutAt = now;
      }
      // only active vessel transitions need another frame
      if (isAnimating) {
        frame = window.requestAnimationFrame(drawFrame);
      }
    };
    // coalesce camera changes with any in-flight position animation
    const handleRotate = (): void => {
      updateVesselPositions();
      if (frame === null) {
        frame = window.requestAnimationFrame(drawFrame);
      }
    };
    updateVesselPositions();
    map.on("rotate", handleRotate);
    frame = window.requestAnimationFrame(drawFrame);
    // release only this map's rotation listener and unfinished layout
    return () => {
      map.off("rotate", handleRotate);
      if (frame !== null) {
        window.cancelAnimationFrame(frame);
      }
    };
  }, [animatedVessels, map, terminal, mate, terminals, routeKey]);

  // initialize map when mapRef is available
  useEffect(() => {
    // map ref guard
    if (isNull(mapRef.current)) {
      return;
    }
    const map = new Mapbox({
      accessToken: process.env.MAPBOX_ACCESS_TOKEN,
      container: mapRef.current,
      bounds: new LngLatBounds(
        { lat: DEFAULT_TOP, lon: DEFAULT_LEFT },
        { lat: DEFAULT_BOTTOM, lon: DEFAULT_RIGHT }
      ),
      style:
        theme === "dark"
          ? "mapbox://styles/ferryfyi/ckvzb5jy11hmj14o4imlemf5h"
          : "mapbox://styles/ferryfyi/ckvzbpoh21ggd14pdjorf1z5x",
    });
    activeMapRef.current = map;
    lastFittedVesselsRef.current = null;
    lastFittedTerminalsRef.current = null;
    map.addControl(new NavigationControl({ showCompass: false }));
    // html markers can render while background tiles are still loading
    setMap(map);
    return () => {
      // cleanup map instance
      if (activeMapRef.current === map) {
        activeMapRef.current = null;
      }
      removeRenderedMarkers(markersRef.current);
      markersRef.current = [];
      map.remove();
    };
  }, [theme]);

  return (
    <>
      <Header
        share={
          (terminal &&
            mate && {
              shareSurface: "map",
              shareButtonText: "Share Map",
              sharedText: `Map for ${terminal.name} to ${mate.name} ferry route`,
            }) ??
          undefined
        }
        items={[
          ...(terminal?.vesselWatchUrl
            ? [
                {
                  Icon: WSDOTIcon,
                  label: "WSF VesselWatch",
                  url: terminal.vesselWatchUrl,
                  isBottom: true,
                },
              ]
            : []),
        ]}
      >
        <div className="min-w-0 flex-1" />
        <div className="min-w-0 text-center">
          <RouteDropdown
            isOpen={isRouteOpen}
            options={routeOptions}
            selectedLabel={routeLabel}
            setOpen={setRouteOpen}
            onSelect={(event, option) => {
              event.preventDefault();
              setRouteOpen(false);
              setRoute(getSlug(option.terminal.id), getSlug(option.mate.id));
            }}
          />
        </div>
        <span className="ml-2 shrink-0">Map</span>
        <div className="min-w-0 flex-1" />
        <ReloadButton
          ariaLabel="Refresh boat data"
          className="ml-4"
          isReloading={isReloading}
          onClick={() => {
            forceRefreshVessels().catch((error) => {
              // manual refresh failure
              console.error(error);
            });
          }}
        />
      </Header>
      <main
        ref={mapRef}
        className="map-container flex-grow bg-day-normal-light dark:bg-night-normal-dark"
      />
      {/* selected vessel card */}
      {selectedVessel && (
        <VesselDetailsCard
          arrivingTerminal={arrivingTerminal}
          cardRef={vesselCardRef}
          departingTerminal={departingTerminal}
          nextSailingPath={nextSailingPath}
          nextSailingTime={nextSailing?.time ?? null}
          onClose={() => {
            // clear vessel permalink
            selectVessel(null);
          }}
          time={time}
          vessel={selectedVessel}
        />
      )}
      {sourceUpdatedAt && !selectedVessel && (
        <div
          className="pointer-events-none fixed bottom-[calc(4rem+var(--safe-area-inset-bottom)+0.5rem)] left-0 right-0 z-20 flex justify-center"
          data-live-freshness="vessels"
          data-source-updated-at={sourceUpdatedAt}
        >
          <FreshnessPill
            className="pointer-events-auto"
            isRefreshing={isReloading}
            onClick={() => {
              forceRefreshVessels().catch(console.error);
            }}
            sourceUpdatedAt={sourceUpdatedAt}
          />
        </div>
      )}
      {refreshError ? (
        <Toast footerDocked error>
          Could not refresh vessel data. Showing saved data.
        </Toast>
      ) : null}
    </>
  );
};
