import clsx from "clsx";
import { LayoutGroup, motion } from "framer-motion";
import { DateTime } from "luxon";
import React, {
  FunctionComponent,
  PropsWithChildren,
  ReactElement,
  ReactNode,
} from "react";
import { NavLink } from "react-router-dom";
import { Level } from "shared/contracts/bulletins";
import type { Terminal } from "shared/contracts/terminals";

import {
  type GetPath,
  ROUTE_VIEW_ORDER,
  type RouteView,
} from "~/lib/routeViews";
import BellCheckIcon from "~/static/images/icons/solid/bell-check.svg";
import BellAlertIcon from "~/static/images/icons/solid/bell-exclamation.svg";
import BellInfoIcon from "~/static/images/icons/solid/bell-info.svg";
import ScheduleIcon from "~/static/images/icons/solid/calendar-week.svg";
import VideoIcon from "~/static/images/icons/solid/cctv.svg";
import FareIcon from "~/static/images/icons/solid/dollar-sign.svg";
import TerminalIcon from "~/static/images/icons/solid/garage-car.svg";
import NavigationIcon from "~/static/images/icons/solid/location-arrow.svg";
import MapIcon from "~/static/images/icons/solid/map.svg";

// prettier-ignore
import { getBulletinTime, getRouteBulletins, getWaitTime } from "../lib/bulletins";

// dock route navigation above the native inset
const WrapFooter: FunctionComponent<PropsWithChildren> = ({ children }) => (
  <footer
    className={clsx(
      "fixed bottom-0 inset-x-0 z-10",
      "bg-ferry-footer-gradient text-white",
      // honor native bottom inset
      "h-[calc(var(--route-footer-height)+var(--safe-area-inset-bottom))] w-full border-t border-[rgba(255,255,255,0.12)] shadow-up-lg",
      "flex justify-center",
      "animate",
      "pr-safe-right pl-safe-left"
    )}
  >
    <nav
      aria-label="Route navigation"
      className="mx-auto flex h-16 w-full max-w-6xl justify-between"
    >
      {children}
    </nav>
  </footer>
);

// active tab underline
const FooterSelection = (): ReactElement => (
  <motion.span
    className="absolute inset-x-3 bottom-0 h-1 rounded-full bg-white/45"
    layoutId="footer-selection"
    transition={{ duration: 0.22, ease: [0.22, 1, 0.36, 1] }}
  />
);

// footer nav item
const FooterLink: FunctionComponent<
  PropsWithChildren<{ label?: string; path: string }>
> = ({ path, label, children }) => (
  <NavLink
    aria-label={label}
    to={path}
    end
    className={({ isActive }) =>
      clsx(
        "relative flex h-16 min-w-0 flex-1 items-center justify-center border-y-4 border-transparent px-2 sm:px-4",
        isActive ? "text-white" : "text-lighten-high"
      )
    }
  >
    {({ isActive }) => (
      <>
        {children}
        {isActive && <FooterSelection />}
      </>
    )}
  </NavLink>
);

interface Props {
  mate?: Terminal | null;
  terminal: Terminal;
  getPath: GetPath;
  showBulletinAgeOnly?: boolean;
}

interface FooterLinkDefinition {
  decorative?: boolean;
  Icon: React.FunctionComponent<React.SVGAttributes<SVGElement>>;
  label: string;
}

// map visible footer destinations onto the canonical route order
const FOOTER_LINKS: Partial<Record<RouteView, FooterLinkDefinition>> = {
  schedule: { Icon: ScheduleIcon, label: "Schedule" },
  navigation: {
    decorative: true,
    Icon: NavigationIcon,
    label: "Navigation",
  },
  cameras: { Icon: VideoIcon, label: "Cameras" },
  terminal: { Icon: TerminalIcon, label: "Terminal details" },
  map: { Icon: MapIcon, label: "Map" },
  fare: { Icon: FareIcon, label: "Fares" },
};

// fit every route tab within compact mobile screens
export const Footer = (props: Props): ReactElement => {
  const { terminal, mate, getPath, showBulletinAgeOnly } = props;
  // match the alert page visibility across both selected terminals
  const renderBulletins = (): ReactElement => {
    const bulletins = getRouteBulletins(terminal, mate ?? null);
    // keep wait and age text specific to the departure terminal
    const latest = getRouteBulletins(terminal)[0];
    let Icon = BellCheckIcon;
    let colors = "bg-transparent text-white";
    let status = "No alerts";
    // retain the highest visible impact regardless of order or age
    if (bulletins.some((bulletin) => bulletin.level === Level.HIGH)) {
      Icon = BellAlertIcon;
      colors = "bg-stale-light text-white";
      status = "High impact";
    } else if (bulletins.length) {
      Icon = BellInfoIcon;
      colors = "bg-transparent text-yellow-medium";
      status = "Advisory";
    }
    let summary: ReactNode = null;
    // retain recent source context without letting age set severity
    if (
      latest &&
      Math.abs(DateTime.fromSeconds(latest.date).diffNow().as("hours")) < 6
    ) {
      // reserve schedule wait labels for the vehicle wait card
      summary = showBulletinAgeOnly
        ? getBulletinTime(latest)
        : getWaitTime(latest) || getBulletinTime(latest);
    }

    return (
      <NavLink
        key="alerts"
        aria-label="Alerts and bulletins"
        className={clsx(
          "relative flex h-16 min-w-0 flex-1 flex-no-wrap cursor-pointer items-center justify-center border-y-4 border-transparent px-2 sm:px-4",
          colors
        )}
        title={status}
        to={getPath({ view: "alerts" })}
      >
        {({ isActive }) => (
          <>
            {/* keep all navigation icons reachable on narrow screens */}
            {summary && (
              <span className="mr-2 hidden truncate sm:inline">{summary}</span>
            )}
            <Icon aria-hidden="true" className="text-2xl" />
            {isActive && <FooterSelection />}
          </>
        )}
      </NavLink>
    );
  };

  return (
    <>
      <div
        className={clsx(
          "h-16 w-full flex-shrink-0",
          "bg-day-normal-light dark:bg-night-normal-dark"
        )}
      />
      <WrapFooter>
        <LayoutGroup id="footer-nav">
          {ROUTE_VIEW_ORDER.map((view) => {
            // keep alerts reachable even when every notice is hidden
            if (view === "alerts") {
              return renderBulletins();
            }
            const definition = FOOTER_LINKS[view];
            // omit subscribe and any non-footer destinations
            if (!definition) {
              return null;
            }
            const { decorative, Icon, label } = definition;
            return (
              <FooterLink key={view} label={label} path={getPath({ view })}>
                <Icon
                  aria-hidden={decorative || undefined}
                  className="text-2xl"
                />
              </FooterLink>
            );
          })}
        </LayoutGroup>
      </WrapFooter>
      {/* reserve native bottom inset */}
      <div className="h-safe-bottom w-full flex-shrink-0 bg-ferry-footer-gradient" />
    </>
  );
};
