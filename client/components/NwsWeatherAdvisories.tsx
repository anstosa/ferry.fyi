/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */
import { DateTime } from "luxon";
import React, { type ReactElement } from "react";
import type { WeatherAdvisory } from "shared/contracts/weatherAdvisories";

import { AlertBody } from "~/components/AlertBody";
import { AlertSourceTag } from "~/components/AlertSourceTag";
import type { WeatherAdvisoriesState } from "~/lib/useRouteWeatherAdvisories";

// restrict clickable sources to official nws hosts
const getNwsSourceUrl = (value: string | null): string | null => {
  // ignore missing source links
  if (!value) {
    return null;
  }
  try {
    const url = new URL(value);
    const isNwsHost =
      url.hostname === "weather.gov" || url.hostname.endsWith(".weather.gov");
    return url.protocol === "https:" &&
      isNwsHost &&
      !url.username &&
      !url.password &&
      !url.port
      ? url.href
      : null;
  } catch {
    return null;
  }
};

// show the supplied timing in the ferry service time zone
const AdvisoryTime = ({
  label,
  value
}: {
  label: string;
  value: string;
}): ReactElement => (
  <div className="min-w-0">
    <dt className="font-semibold">{label}</dt>
    <dd>
      <time dateTime={value}>
        {DateTime.fromISO(value, { zone: "America/Los_Angeles" }).toFormat(
          "MMM d, h:mm a ZZZZ"
        )}
      </time>
    </dd>
  </div>
);

// render an issued weather message with timing below its title
const AdvisoryCard = ({
  advisory
}: {
  advisory: WeatherAdvisory;
}): ReactElement => {
  const onset = advisory.onsetAt ?? advisory.effectiveAt;
  const startsAt =
    Date.parse(onset) >= Date.parse(advisory.effectiveAt)
      ? onset
      : advisory.effectiveAt;
  const upcoming = Date.parse(startsAt) > Date.now();
  const sourceUrl = getNwsSourceUrl(advisory.url);
  return (
    <li className="border-b border-black/10 py-4 last:border-b-0 dark:border-white/10">
      <article>
        <div className="mb-2 flex flex-wrap items-center gap-2 text-xs">
          <AlertSourceTag source="NWS" />
          {advisory.relevance.crossing ? (
            <span className="font-semibold">Along the crossing</span>
          ) : null}
          {upcoming ? <span className="font-semibold">Upcoming</span> : null}
        </div>
        <h3 className="text-lg font-bold leading-snug text-gray-darkest dark:text-white">
          {advisory.event}
        </h3>
        <dl className="my-3 flex flex-wrap gap-x-4 gap-y-2 text-xs text-gray-600 dark:text-gray-300">
          <AdvisoryTime label="Issued" value={advisory.sentAt} />
          <AdvisoryTime label="Starts" value={startsAt} />
          {advisory.endsAt ? (
            <AdvisoryTime label="Expected end" value={advisory.endsAt} />
          ) : null}
          <AdvisoryTime label="Message expires" value={advisory.expiresAt} />
        </dl>
        {advisory.headline && advisory.headline !== advisory.event ? (
          <p className="mt-1 break-words text-sm">{advisory.headline}</p>
        ) : null}
        {advisory.area ? (
          <p className="mt-2 break-words text-sm text-gray-600 dark:text-gray-300">
            Affected area: {advisory.area}
          </p>
        ) : null}

        {advisory.description ? (
          <AlertBody
            className="mt-2 text-sm leading-relaxed"
            text={advisory.description}
          />
        ) : null}
        {advisory.instruction ? (
          <AlertBody
            className="mt-2 text-sm leading-relaxed"
            text={advisory.instruction}
          />
        ) : null}
        {sourceUrl ? (
          <a
            className="mt-2 inline-block text-sm font-semibold text-blue-dark underline dark:text-[#b8e4f0]"
            href={sourceUrl}
          >
            Read the NWS advisory
          </a>
        ) : null}
      </article>
    </li>
  );
};

// retain source availability without a separate weather heading or introduction
export const NwsWeatherStatus = ({
  weather
}: {
  weather: WeatherAdvisoriesState;
}): ReactElement | null => {
  // settled weather results need neither a placeholder nor an extra heading
  if (typeof weather === "object") {
    return null;
  }
  let summary = "Checking NWS weather advisories";
  // keep missing evidence distinct from a qualified empty result
  if (weather === "unavailable") {
    summary = "Current NWS weather advisories are unavailable.";
  }
  return (
    <p
      aria-live="polite"
      className="mt-2 text-sm text-gray-600 dark:text-gray-300"
    >
      {summary}
    </p>
  );
};

// insert weather cards directly into the shared route alert list
export const NwsWeatherAdvisories = ({
  weather
}: {
  weather: WeatherAdvisoriesState;
}): ReactElement => (
  <>
    {typeof weather === "object"
      ? weather.advisories.map(
          // render each distinct message once
          (advisory) => <AdvisoryCard advisory={advisory} key={advisory.id} />
        )
      : null}
  </>
);
