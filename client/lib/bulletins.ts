import { DateTime } from "luxon";
import type { Bulletin } from "shared/contracts/bulletins";
import type { Terminal } from "shared/contracts/terminals";
import { getWaitTimeBulletinChunks } from "shared/lib/bulletins";
import { round } from "shared/lib/math";
import { capitalize } from "shared/lib/strings";

const WAIT_NUMBER_HOURS_MATCH =
  /(?<![\d/.])(\d+(?:\.\d+)?)[\s-]+(?:hours?|hrs?)\b/i;
const WAIT_SPELL_HOURS_MATCH =
  /\b(one|two|three|four|five|six)(?:\s+(1\/2|½))?[\s-]+(?:hours?|hrs?)\b/i;
const WAIT_MINUTES_MATCH = /(?<![\d/.])(\d+)[\s-]+(?:minutes?|mins?)\b/i;
const HOURS_BY_SPELLED: Record<string, number> = {
  one: 1,
  two: 2,
  three: 3,
  four: 4,
  five: 5,
  six: 6,
};

export { getRouteBulletins } from "shared/lib/bulletins";

// summarize only a current vehicle queue named by the title
export const getWaitTime = ({ title }: Bulletin): string | null => {
  const waitTitle = getWaitTimeBulletinChunks({ title })[0];
  // keep shuttle and ticketing waits out of the departure vehicle summary
  if (!waitTitle) {
    return null;
  }
  let match = waitTitle.match(WAIT_NUMBER_HOURS_MATCH);
  // read explicit hours from the accepted measurement
  if (match) {
    const [, hours] = match;
    return `${hours}hr wait`;
  }

  match = waitTitle.match(WAIT_SPELL_HOURS_MATCH);
  // keep fractional spelled hours attached to their measurement
  if (match) {
    const [, hours, minutes] = match;
    return `${HOURS_BY_SPELLED[hours.toLowerCase()]}${
      minutes === "1/2" || minutes === "½" ? ".5" : ""
    }hr wait`;
  }

  match = waitTitle.match(WAIT_MINUTES_MATCH);
  // show long minute measurements as hours
  if (match) {
    const [, minutesString] = match;
    const minutes = Number(minutesString);
    return minutes >= 60 ? `${minutes / 60}hr wait` : `${minutes}min wait`;
  }
  return null;
};

export const getBulletinTime = (
  bulletin: Bulletin,
  now: DateTime = DateTime.local()
): string => {
  const time = DateTime.fromSeconds(bulletin.date);
  const diff = time.diff(now);
  if (Math.abs(diff.as("hours")) < 1) {
    const mins = round(Math.abs(diff.as("minutes")));
    return `${mins} min${mins > 1 ? "s" : ""} ago`;
  }
  if (time.hasSame(now, "day")) {
    return time.toFormat("h:mm a");
  }
  return capitalize(time.toRelativeCalendar() ?? "");
};

export const getLastBulletinTime = (terminal: Terminal): string =>
  getBulletinTime(terminal.bulletins[0]);
