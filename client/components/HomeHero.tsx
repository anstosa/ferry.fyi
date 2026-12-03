import React, { type ReactElement } from "react";
import { Link } from "react-router-dom";

import logo from "~/static/images/icon_monochrome-256.png?inline";
import TicketIcon from "~/static/images/icons/solid/ticket.svg";
import TrophyIcon from "~/static/images/icons/solid/trophy.svg";

const QUICK_LINK_CLASSES =
  "inline-flex items-center gap-2 rounded-full border border-white/30 bg-white/10 px-3 py-1.5 text-sm font-bold shadow-sm transition hover:bg-white/20 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-white";

// let wrapped homepage copy fit above the ad and terminal directory
export const HomeHero = ({
  leaderboardsEnabled,
}: {
  leaderboardsEnabled: boolean;
}): ReactElement => (
  <div className="flex min-h-[calc(16rem+var(--safe-area-inset-top))] w-full flex-col items-center justify-center pt-safe-top pb-8">
    <img
      alt=""
      className="w-28"
      fetchPriority="high"
      height={112}
      src={logo}
      width={112}
    />
    <p className="text-4xl font-bold leading-tight sm:text-5xl">Ferry FYI</p>
    {/* lead with the rider's question while keeping the service name visible */}
    <h1 className="mt-1 max-w-xl px-4 text-center text-lg font-semibold leading-tight sm:text-xl">
      Washington State Ferries schedules
    </h1>
    <p className="mt-2 max-w-xl px-4 text-center text-sm">
      Choose a departure terminal to find sailing times, WSF wait reports,
      terminal cameras, capacity forecasts, service alerts and fares.
    </p>
    <nav aria-label="Quick links" className="mt-3 flex items-center gap-3">
      <Link className={QUICK_LINK_CLASSES} to="/tickets">
        <TicketIcon aria-hidden="true" className="h-4 w-4" />
        Tickets
      </Link>
      {leaderboardsEnabled ? (
        <Link className={QUICK_LINK_CLASSES} to="/leaderboards">
          <TrophyIcon aria-hidden="true" className="h-4 w-4" />
          Leaderboards
        </Link>
      ) : null}
    </nav>
  </div>
);
