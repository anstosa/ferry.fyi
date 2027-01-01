/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */
import React, { type ReactElement, type ReactNode } from "react";
import type { PublicSsrNotices } from "shared/contracts/ssr";

import { AlertBody } from "~/components/AlertBody";
import { AlertSourceTag, AllTerminalsTag } from "~/components/AlertSourceTag";
import {
  NwsWeatherAdvisories,
  NwsWeatherStatus
} from "~/components/NwsWeatherAdvisories";
import type { WeatherAdvisoriesState } from "~/lib/useRouteWeatherAdvisories";

// keep weather first and all publishers in one ungrouped list
export const RouteAlertsList = ({
  children,
  notices,
  weather
}: {
  children?: ReactNode;
  notices?: PublicSsrNotices;
  weather?: WeatherAdvisoriesState;
}): ReactElement => (
  <>
    {weather === undefined ? null : <NwsWeatherStatus weather={weather} />}
    <ul aria-label="Route alerts" className="mt-2">
      {weather === undefined ? null : (
        <NwsWeatherAdvisories weather={weather} />
      )}
      {[
        ...(notices?.maintenance.enabled
          ? [
              {
                id: "maintenance",
                title: "Service notice",
                body: notices.maintenance.message
              }
            ]
          : []),
        ...(notices?.announcements ?? [])
      ].map(
        // label app-published notices without borrowing a provider identity
        (notice) => (
          <li
            className="border-b border-black/10 py-4 last:border-b-0 dark:border-white/10"
            key={notice.id}
          >
            <article>
              <div className="mb-2 flex flex-wrap items-center gap-2">
                <AlertSourceTag source="Ferry FYI" />
                <AllTerminalsTag />
              </div>
              <h3 className="text-lg font-bold leading-snug text-gray-darkest dark:text-white">
                {notice.title}
              </h3>
              <AlertBody
                className="mt-2 text-sm leading-relaxed"
                text={notice.body}
              />
            </article>
          </li>
        )
      )}
      {children}
    </ul>
  </>
);
