/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */
import { DateTime } from "luxon";

import { type Bulletin, Level } from "../contracts/bulletins";
import type { Terminal } from "../contracts/terminals";
import terminals from "../data/terminals.json";
import { isSuppressedBulletin } from "./bulletins";

type WaitQualifier = "about" | "up to" | "at least" | "over" | "under";
type ScheduleTerminal = Pick<Terminal, "id" | "name" | "abbreviation">;

export type ScheduleWait =
  | { minutes: number; qualifier?: WaitQualifier }
  | { minMinutes: number; maxMinutes: number };

const NUMBER_WORDS = ["zero", "one", "two", "three", "four", "five", "six"];
const AMOUNT = String.raw`(?:${NUMBER_WORDS.join("|")})(?: 1/2| ½)?|half(?: an?)?|½|[+−-]?(?:\d+(?:[.,/]\d+)*|\.\d+)`;
const UNIT = "hours?|hrs?|minutes?|mins?";
const UNIT_JOIN = String.raw`(?:\s*-\s*|\s+)`;
const QUALIFIER =
  "about|approximately|up to|at most|at least|more than|over|less than|under";
const DURATION = String.raw`(?:(?<prefix>${QUALIFIER})\s+)?(?:(?<min>${AMOUNT})(?:${UNIT_JOIN}(?<minUnit>${UNIT}))?(?:\s*[-–]\s*|\s+to\s+))?(?<amount>${AMOUNT})${UNIT_JOIN}(?<unit>${UNIT})\b(?:\s+(?<suffix>or more))?`;
const DURATION_BEFORE_WAIT = new RegExp(
  String.raw`(?<![\w.,:/+—−-])${DURATION}\s+wait\b(?:\s+(?<afterWait>or more))?`,
  "g"
);
const DURATION_AFTER_WAIT = new RegExp(
  String.raw`\bwait\s+of\s+${DURATION}`,
  "g"
);
const INCOMPLETE_PREFIX = new RegExp(
  String.raw`(?:\b(?:to|between|and|or|than|from|least|most|roughly|around|nearly|negative)|\b(?:${AMOUNT})(?:${UNIT_JOIN}(?:${UNIT})| and an?)?|[+−–—/-])\s*$`
);
const INCOMPLETE_SUFFIX = new RegExp(
  String.raw`^\s*(?:(?:[-–—+]\s*|(?:to|or|and)\s+)(?:${AMOUNT})\b|or less\b|(?:min(?:imum)?|max(?:imum)?)\b)`
);
const NONCURRENT_WAIT =
  /\b(?:not|no|never|previously|earlier|formerly|yesterday|tomorrow|was|were|if|would|could|may|might|cleared|lifted|withdrawn|expired|resolved)\b/;
const WITHDRAWN_REPORT =
  /\b(?:(?:this|the) report|(?:(?:vehicle|terminal) )?wait report|queue report)(?: at (?:the )?[a-z]+(?: [a-z]+){0,4}?)? (?:has (?:since )?been |is |was )?(?:withdrawn|rescinded|retracted|cancelled|canceled|no longer (?:in effect|valid|current))\b/;
const WITHDRAWN_QUEUE =
  /\b(?:no longer (?:an? |any )?(?:(?:vehicle|car|terminal) )?wait|wait(?: time)?(?: at (?:the )?[a-z]+(?: [a-z]+){0,4}?)? (?:has |is |was )?(?:cleared|ended|resolved|withdrawn|lifted|no longer (?:in effect|valid|current)))\b/;

const TERMINAL_HEADING =
  /^(?:([a-z]+(?: [a-z]+){0,4}?) (?:ferry )?)?terminal (?:(?:vehicle |queue )?wait(?: time)?(?: report| status)?|status)(?=\s*(?:[:.]|$))/;
const WAIT_HEADING =
  /^(?:vehicle|car|auto|queue) waits?(?: (?:time|report|status))?(?=\s*(?:[:.]|$))/;
const GENERIC_HEADING =
  /^(?:terminal update|service update|wait report|travel alert)[.:]?$/;
const VEHICLE_WAIT =
  /(?<!non-)\b(?:vehicle|car|auto)(?: queue)? waits?\b|\bwait(?:s|ing)?\b.*\bfor (?:drivers|vehicles|vehicular traffic|vehicle traffic|cars|motorists)\b/;
const SERVICE_WAIT_INSTRUCTION = /^(?:please )?wait (?:for|before|until)\b/;
const OTHER_ACTIVITY = String.raw`(?:(?:accessibility |accessible )?shuttles?|ticketing|(?:ferry )?tickets?|ticket purchas(?:e|es|ing)|(?:foot|walk-on) passengers|pedestrians|boarding passes)`;
const NON_VEHICLE_WAIT = new RegExp(
  String.raw`\b(?:${OTHER_ACTIVITY})\s+(?:service\s+)?wait\b|\bwait(?:s|ing)?\b.*\b(?:for|to) (?:an? |the )?(?:(?:buy|purchase|get|board|take) (?:an? |the )?)?(?:${OTHER_ACTIVITY})\b`
);
const WAIT_LOCATION = new RegExp(
  String.raw`\bwait(?:s| time| report)?(?: of (?:(?:${QUALIFIER}) )?(?:${AMOUNT})${UNIT_JOIN}(?:${UNIT}))?(?: for (?:drivers|vehicles|vehicle traffic|cars|motorists))?(?: (?:is|currently|being|reported)){0,4} at (?:the )?`,
  "g"
);
const APPLIES_LOCATION =
  /\b(?:this|the) (?:(?:vehicle |queue |wait )?report|vehicle wait) applies at (?:the )?/g;
const LOCATION_TAIL =
  /^(?:[.!?;]*$|,? (?:for|near|while|before|after|until|during|today|tonight|currently|boarding|please|use|follow|is|are|has|have|to board)\b)/;
const LOCATION_CONJUNCTION =
  /^(?:\s*[/,&]\s*(?:(?:and|or) )?| (?:and|or) )(?:at )?(?:the )?/;
const REPORT_SCOPE =
  /^(?:this|the) (?:(?:vehicle |queue |wait )?report|vehicle wait) applies at (?:the )?[a-z]+(?: [a-z]+){0,5}[.!]?$/;
const ROUTE_HEADING =
  /^(?:all(?: routes)?|[a-z][a-z ]{0,30}(?:\s*\/\s*[a-z][a-z ]{0,30}){1,3})$/;
const BROAD_ALIAS =
  /^(?:whidbey(?: ?island)?|downtown|pioneer ?square|san ?juan ?islands?)$/;
const POINT_OR_PORT = /^(?:point|port) ([a-z ]+)$/i;
const PT_NAME_SUFFIXES = Object.values(terminals).flatMap(
  ({ name }) => POINT_OR_PORT.exec(name)?.[1] ?? []
);
const DOTTED_PT = new RegExp(
  String.raw`\bpt\.(?=[^\S\r\n]+(?:${PT_NAME_SUFFIXES.join("|")})\b)`,
  "gi"
);
const RANGE_START = new RegExp(
  String.raw`(?:\b(?:${AMOUNT}|several|few|many))(?:${UNIT_JOIN}(?:${UNIT}))?$`
);
const RANGE_END = new RegExp(
  String.raw`^(?:(?:${QUALIFIER}) )?(?:${AMOUNT}|several|few|many)\b`
);

interface TextUnit {
  text: string;
  search: string;
  separator: string;
  queue: boolean;
}

interface BulletinText {
  title: TextUnit[];
  description: TextUnit[];
}

// normalize search text while retaining the source units for display
const searchable = (value: string): string =>
  value.trim().toLowerCase().replace(/\s+/g, " ");

// recover source clauses and their original separators
const splitUnits = (value: string): TextUnit[] => {
  const delimiter = /\s*\r?\n\s*|(?<=[.!?;])[^\S\r\n]+|\s+[-–—|]\s+/g;
  // preserve source offsets while keeping known dotted names in one clause
  const scan = value.replace(DOTTED_PT, "pt ");
  const units: TextUnit[] = [];
  let start = 0;
  let separator = "";

  // keep spaced ranges within a single clause
  for (const match of scan.matchAll(delimiter)) {
    const text = value.slice(start, match.index);
    const search = searchable(scan.slice(start, match.index));
    // a dash between amounts belongs to the duration
    if (
      /^[-–—]$/.test(match[0].trim()) &&
      RANGE_START.test(search) &&
      RANGE_END.test(searchable(scan.slice(match.index + match[0].length)))
    ) {
      continue;
    }
    units.push({ text, search, separator, queue: false });
    start = match.index + match[0].length;
    separator = match[0];
  }

  const text = value.slice(start);
  units.push({
    text,
    search: searchable(scan.slice(start)),
    separator,
    queue: false
  });
  return units;
};

const HTML_ENTITIES: Record<string, string> = {
  amp: "&",
  apos: "'",
  quot: '"',
  lt: "<",
  gt: ">",
  nbsp: "\u00a0",
  ensp: "\u2002",
  emsp: "\u2003",
  thinsp: "\u2009",
  ndash: "–",
  mdash: "—",
  frac12: "½"
};

// recover visible text from the html fallback without using a browser parser
const normalizeHtml = (html: string): string =>
  html
    .replace(/<!--[^]*?(?:-->|$)/g, "")
    .replace(/<(script|style)\b[^>]*>[^]*?(?:<\/\1\s*>|$)/gi, "")
    .replace(/[\r\n\t]+/g, " ")
    // keep paragraph, line and list boundaries while removing markup
    .replace(
      /<\/?([a-z][\w:-]*)(?:[^"'>]|"[^"]*"|'[^']*')*>/gi,
      (_, tag: string) =>
        /^(?:br|p|div|li|ul|ol|h[1-6]|section|article|tr|td|hr)$/i.test(tag)
          ? "\n"
          : ""
    )
    // decode entities after stripping tags so encoded markup remains plain text
    .replace(/&(#\d+|#x[\da-f]+|[a-z]+);/gi, (entity, code: string) => {
      // common text and space entities cover the wait grammar
      if (!code.startsWith("#")) {
        const name = code.toLowerCase();
        return Object.prototype.hasOwnProperty.call(HTML_ENTITIES, name)
          ? HTML_ENTITIES[name]
          : entity;
      }
      const hex = code[1].toLowerCase() === "x";
      const point = Number.parseInt(code.slice(hex ? 2 : 1), hex ? 16 : 10);
      return point > 0 &&
        point <= 0x10ffff &&
        (point < 0xd800 || point > 0xdfff)
        ? String.fromCodePoint(point)
        : entity;
    })
    .replace(/(?:[ \t]*\n[ \t]*)+/g, "\n")
    .trim();

// exclude service instructions before testing for a queue signal
const isQueueClause = (value: string, governed: boolean): boolean =>
  !SERVICE_WAIT_INSTRUCTION.test(value) &&
  !NON_VEHICLE_WAIT.test(value) &&
  (VEHICLE_WAIT.test(value) || (governed && /\bwait(?:s|ing)?\b/.test(value)));

// recognize status headings that can govern following queue statements
const isWaitHeading = ({ search }: TextUnit): boolean =>
  TERMINAL_HEADING.test(search) || WAIT_HEADING.test(search);

// classify wait statements and their immediately attached framing
const classifyUnits = (value: string, titleGoverns: boolean): TextUnit[] => {
  const units = splitUnits(value);
  let governed = titleGoverns;
  // read headings forward so their queue context applies to later statements
  for (const unit of units) {
    governed ||= isWaitHeading(unit);
    unit.queue = isQueueClause(unit.search, governed);
  }
  return units;
};

// prefer existing plain text and safely recover visible html text when absent
const getBulletinText = (bulletin: Readonly<Bulletin>): BulletinText => {
  const bodyText = bulletin.bodyText?.trim()
    ? bulletin.bodyText
    : normalizeHtml(bulletin.bodyHTML ?? "");
  const title = classifyUnits(bulletin.title, false);
  return {
    title,
    description: classifyUnits(bodyText, title.some(isWaitHeading))
  };
};

const QUALIFIERS: Record<string, WaitQualifier> = {
  about: "about",
  approximately: "about",
  "up to": "up to",
  "at most": "up to",
  "at least": "at least",
  "or more": "at least",
  "more than": "over",
  over: "over",
  "less than": "under",
  under: "under"
};

// convert a supported source amount to an exact whole minute value
const toMinutes = (amount: string, unit: string): number | null => {
  const hours = unit.startsWith("h");
  const [word, fraction] = amount.split(" ");
  const wordValue = NUMBER_WORDS.indexOf(word);
  let value: number;
  // half-hour expressions always require hour units
  if (/^(?:half(?: an?)?|1\/2|½)$/.test(amount)) {
    value = 0.5;
  } else if (wordValue >= 0) {
    value = wordValue + (fraction ? 0.5 : 0);
  } else if (/^(?:\d+|\d*\.5)$/.test(amount)) {
    value = Number(amount);
  } else {
    return null;
  }
  const minutes = value * (hours ? 60 : 1);
  return Number.isSafeInteger(minutes) &&
    (hours || (!fraction && !/[./½]|half/.test(amount)))
    ? minutes
    : null;
};

// read a complete expression and reject unsupported or conflicting modifiers
const getDuration = (match: RegExpMatchArray): ScheduleWait | null => {
  const { amount, unit, min, minUnit, prefix, suffix, afterWait } =
    match.groups ?? {};
  const minutes = toMinutes(amount, unit);
  const qualifier = QUALIFIERS[prefix ?? suffix ?? afterWait];

  // a repeated lower bound is compatible only with that same bound
  if (
    minutes === null ||
    (minutes === 0 && qualifier === "under") ||
    ((suffix || afterWait) && qualifier !== "at least")
  ) {
    return null;
  }
  // ranges need ordered amounts in the same unit
  if (min !== undefined) {
    const minMinutes = toMinutes(min, unit);
    // an open or qualified range cannot be represented as a simple interval
    if (
      qualifier ||
      (minUnit && minUnit.startsWith("h") !== unit.startsWith("h")) ||
      minMinutes === null ||
      minMinutes >= minutes
    ) {
      return null;
    }
    return { minMinutes, maxMinutes: minutes };
  }
  return qualifier ? { minutes, qualifier } : { minutes };
};

// extract one consistent amount from the queue clauses of a field
const extractWait = (units: TextUnit[]): ScheduleWait | null => {
  let result: ScheduleWait | null = null;
  // check every explicitly stated measurement for agreement
  for (const { search, queue } of units) {
    // service text supplies no measurement
    if (!queue) {
      continue;
    }
    const measurements = [
      ...search.matchAll(DURATION_BEFORE_WAIT),
      ...search.matchAll(DURATION_AFTER_WAIT)
    ];
    // reject stale, negated and malformed measurements in the same field
    for (const match of measurements) {
      const before = search.slice(0, match.index);
      const after = search.slice(match.index + match[0].length);
      const wait = getDuration(match);
      // do not recover a plausible substring from a larger wait expression
      if (
        NONCURRENT_WAIT.test(search) ||
        INCOMPLETE_PREFIX.test(before) ||
        INCOMPLETE_SUFFIX.test(after) ||
        !wait ||
        (result && JSON.stringify(result) !== JSON.stringify(wait))
      ) {
        return null;
      }
      result = wait;
    }
  }
  return result;
};

// extract a vehicle wait from the headline and its status heading
export const extractWaitFromTitle = (title: string): ScheduleWait | null =>
  extractWait(classifyUnits(title, false));

// extract a vehicle wait from plain description text and its governing title
export const extractWaitFromDescription = (
  description: string,
  title = ""
): ScheduleWait | null => {
  const titleGoverns = splitUnits(title).some(isWaitHeading);
  return extractWait(classifyUnits(description, titleGoverns));
};

const QUALIFIER_LABELS: Record<WaitQualifier, string> = {
  about: "About",
  "up to": "Up to",
  "at least": "At Least",
  over: "More Than",
  under: "Less Than"
};

// spell the small whole hour values used in WSF reports
const formatHours = (minutes: number): string => {
  const hours = minutes / 60;
  const word = NUMBER_WORDS[hours];
  return word ? word[0].toUpperCase() + word.slice(1) : String(hours);
};

// render one consistent label without adding precision to the report
export const formatScheduleWait = (wait: ScheduleWait): string => {
  // retain the two endpoints and use hours only when both fit
  if ("minMinutes" in wait) {
    const { minMinutes, maxMinutes } = wait;
    return minMinutes > 0 && minMinutes % 60 === 0 && maxMinutes % 60 === 0
      ? `${formatHours(minMinutes)}–${formatHours(maxMinutes)} Hour Wait`
      : `${minMinutes}–${maxMinutes} Minute Wait`;
  }
  const { minutes, qualifier } = wait;
  const duration =
    minutes > 0 && minutes % 60 === 0
      ? `${formatHours(minutes)} Hour Wait`
      : `${minutes} Minute Wait`;
  return qualifier ? `${QUALIFIER_LABELS[qualifier]} ${duration}` : duration;
};

// register canonical names, physical aliases and explicit terminal codes
const getTerminalNames = (route: ScheduleTerminal[] = []) => {
  const names = new Map<string, Map<string, boolean>>();
  // record all identities so a collision survives lookup
  const add = (name: string, id: string, requiresTerminal = false) => {
    const alias = searchable(name);
    // regional and URL-only aliases cannot identify a physical queue
    if (!alias || BROAD_ALIAS.test(alias)) {
      return;
    }
    const matches = names.get(alias) ?? new Map<string, boolean>();
    matches.set(id, (matches.get(id) ?? true) && requiresTerminal);
    names.set(alias, matches);
  };

  // prefer canonical forms and require terminal syntax for short codes
  for (const [id, entry] of Object.entries(terminals)) {
    const { name, abbreviation, aliases } = entry;
    add(name, id);
    add(abbreviation, id, true);
    const ptSuffix = POINT_OR_PORT.exec(name)?.[1];
    // the full shortened name identifies a terminal without the bare code
    if (ptSuffix) {
      add(`Pt ${ptSuffix}`, id);
    }
    // accept specific spaced physical names while guarding short aliases
    for (const alias of aliases) {
      add(alias, id, alias !== "keystone" && !alias.includes(" "));
      // island names are usable when they are specific to the terminal
      if (alias === `${name.toLowerCase()}island`) {
        add(`${name} Island`, id);
      }
    }
  }

  // admit the display identities of the two actual route terminals
  for (const { id, name, abbreviation } of route) {
    add(name, id, name.length < 4);
    add(abbreviation, id, true);
  }
  return names;
};

// look up an exact location and enforce terminal syntax for ambiguous aliases
const getNamedIds = (
  place: string,
  names: ReturnType<typeof getTerminalNames>,
  hasTerminal = false
): string[] => {
  const tail = / (?:ferry )?terminal$/.exec(place);
  const ids = names.get(tail ? place.slice(0, tail.index) : place);
  return [...(ids ?? [])]
    .filter(([, requiresTerminal]) => hasTerminal || tail || !requiresTerminal)
    .map(([id]) => id);
};

// find explicit queue locations without treating destinations as evidence
const resolveQueueTerminal = (
  { title, description }: BulletinText,
  route: ScheduleTerminal[]
): string | null => {
  const names = getTerminalNames(route);
  const location = new RegExp(
    `^(?:${[...names.keys()]
      .sort((a, b) => b.length - a.length)
      .map((name) => name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
      .join("|")})(?: (?:ferry )?terminal)?\\b`
  );
  const ids = new Set<string>();
  // keep evidence from both fields even when only one supplies the duration
  for (const units of [title, description]) {
    // pair standalone terminal labels with their following queue clause
    for (const [index, unit] of units.entries()) {
      const heading = TERMINAL_HEADING.exec(unit.search);
      // a named status heading must resolve to a physical terminal
      if (
        heading?.[1] &&
        (unit.queue || /^[:.]?$/.test(unit.search.slice(heading[0].length)))
      ) {
        const matches = getNamedIds(heading[1], names, true);
        // unresolved explicit scope cannot corroborate the other phrases
        if (!matches.length) {
          return null;
        }
        matches.forEach((id) => ids.add(id));
      }
      // a title or line like "mukilteo — vehicle wait for drivers" names the queue
      if (
        units[index + 1]?.queue &&
        !getNamedIds(units[index - 1]?.search ?? "", names).length
      ) {
        getNamedIds(unit.search.replace(/:$/, ""), names).forEach((id) =>
          ids.add(id)
        );
      }
      const references = [...unit.search.matchAll(APPLIES_LOCATION)];
      // bare "at" only counts when attached to an identified queue statement
      if (unit.queue) {
        references.push(...unit.search.matchAll(WAIT_LOCATION));
      }
      // include coordinated locations in the ambiguity check
      for (const reference of references) {
        let place = unit.search.slice(reference.index + reference[0].length);
        // each explicit member must resolve, even if an earlier one did
        for (;;) {
          const match = location.exec(place);
          const matches = match ? getNamedIds(match[0], names) : [];
          // an unknown name or a code without terminal syntax is unresolved
          if (!match || !matches.length) {
            return null;
          }
          matches.forEach((id) => ids.add(id));
          const rest = place.slice(match[0].length);
          // a service detail or destination phrase ends the location
          if (LOCATION_TAIL.test(rest)) {
            break;
          }
          const conjunction = LOCATION_CONJUNCTION.exec(rest);
          // reject a partial catalog match that continues into another name
          if (!conjunction) {
            return null;
          }
          place = rest.slice(conjunction[0].length);
        }
      }
    }
  }
  return ids.size === 1 ? [...ids][0] : null;
};

// check report validity, route scope and explicit departure-terminal attribution
export const getEligibleScheduleWait = (
  bulletin: Readonly<Bulletin>,
  departure: ScheduleTerminal,
  arrival: ScheduleTerminal
): ScheduleWait | null => {
  const routeTerminals = bulletin.routePrefix.split("/");
  // retain the existing low-level and unrelated-route exclusions
  if (
    bulletin.level === Level.LOW ||
    isSuppressedBulletin(bulletin) ||
    (bulletin.routePrefix !== "All" &&
      (!routeTerminals.includes(departure.abbreviation) ||
        !routeTerminals.includes(arrival.abbreviation)))
  ) {
    return null;
  }

  const text = getBulletinText(bulletin);
  // a withdrawal governs the entire report
  if (
    [...text.title, ...text.description].some(
      (unit) =>
        WITHDRAWN_REPORT.test(unit.search) ||
        (unit.queue && WITHDRAWN_QUEUE.test(unit.search))
    )
  ) {
    return null;
  }
  const wait = extractWait(text.title) ?? extractWait(text.description);
  return wait &&
    resolveQueueTerminal(text, [departure, arrival]) === departure.id
    ? wait
    : null;
};

// join retained clauses while preserving adjacent source punctuation and spacing
const projectUnits = (units: TextUnit[]): string => {
  let result = "";
  let previous = -1;
  // preserve source separators between consecutive service clauses
  for (const [index, unit] of units.entries()) {
    // omit queue units and empty framing
    if (unit.queue || !unit.search) {
      continue;
    }
    const separator = previous === index - 1 ? unit.separator : " ";
    result += separator + unit.text;
    previous = index;
  }
  return result.trim();
};

const catalogNames = getTerminalNames();

// omit framing belonging to an identified queue report
const markQueueFraming = (units: TextUnit[], hasFollowingQueue = false) => {
  let followingQueue = hasFollowingQueue;
  // work backward so adjacent route and named headings follow the queue unit
  for (let index = units.length - 1; index >= 0; index--) {
    const unit = units[index];
    const heading = TERMINAL_HEADING.exec(unit.search);
    const location = unit.search.replace(/[:.]$/, "");
    unit.queue ||=
      (heading !== null &&
        /^[:.]?$/.test(unit.search.slice(heading[0].length))) ||
      REPORT_SCOPE.test(unit.search) ||
      (followingQueue &&
        (ROUTE_HEADING.test(location) ||
          getNamedIds(location, catalogNames).length > 0));
    followingQueue = unit.queue;
  }
};

// project only independent service text for the schedule notice region
export const projectScheduleServiceNotice = (
  bulletin: Readonly<Bulletin>
): { title: string; bodyText: string } | null => {
  const text = getBulletinText(bulletin);
  // regular service notices keep their existing display text
  if (![...text.title, ...text.description].some((unit) => unit.queue)) {
    return { title: bulletin.title, bodyText: bulletin.bodyText };
  }
  markQueueFraming(
    text.title,
    text.description.some((unit) => unit.queue)
  );
  markQueueFraming(text.description);
  const title = projectUnits(text.title);
  const bodyText = projectUnits(text.description);
  // a generic heading alone cannot carry an independent service notice
  if (!bodyText && GENERIC_HEADING.test(searchable(title))) {
    return null;
  }
  return title || bodyText
    ? { title: title || "WSF service notice", bodyText }
    : null;
};

// apply the same positive pacific source-time validity in sorting and display
export const getScheduleWaitSourceTime = (value: number): number | null =>
  Number.isFinite(value) &&
  value > 0 &&
  DateTime.fromSeconds(value, { zone: "America/Los_Angeles" }).isValid
    ? value
    : null;
