/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */
import { type Bulletin, Level } from "shared/contracts/bulletins";

const DELAY_ALERT_MATCH =
  /\b(delay|delayed|delays|late|behind schedule|running behind)\b/i;
const FERRY_RIDERS_OPINION_GROUP_MATCH =
  /\bferry\s+riders\s+opinion\s+group\b/i;
const RUNNING_LATE_MATCH = /\brunning\b.*\blate\b/i;
const SAILING_CONTEXT_MATCH =
  /\b(arrival|arrivals|boat|departure|departures|ferry|sailing|sailings|service|vessel)\b/i;
const SENTENCE_SPLIT_MATCH = /[.!?\n]+/;
const TIDAL_CANCELLATION_MATCH = /\b(cancell?ed|cancell?ations?|cancel)\b/i;
const TIDE_CONTEXT_MATCH = /\bextreme low tide|low tide|tidal|tide\b/i;
const WAIT_NUMBER_HOURS_MATCH = /^[^\d]*\d+[ -]+(?:Hours?|Hrs?) Wait\b/i;
const WAIT_SPELL_HOURS_MATCH =
  /\b(?:one|two|three|four|five|six)(?: 1\/2)?[ -]+(?:Hours?|Hrs?) Wait\b/i;
const WAIT_MINUTES_MATCH = /^[^\d]*\d+[ -]+(?:Minutes?|Mins?) Wait\b/i;
const ELLIPTICAL_WAIT =
  /^ ((?:(?:no longer|now|currently|still|a|an|about|up to) )*)(\d+ (?:minutes?|mins?|hours?|hrs?))(.*) $/;
const ELLIPTICAL_CLEARANCE =
  /^ (?:(?:has|is|now) )?(?:cleared|resolved|ended|dissipated)$/;

interface BulletinInput {
  bodyHTML?: string;
  bodyText?: string;
  title: string;
}

const CANCELLATION_ACTIONS = [
  "cancel",
  "cancels",
  "canceled",
  "cancelled",
  "canceling",
  "cancelling"
];
const CANCELLATION_WORDS = [
  ...CANCELLATION_ACTIONS,
  "cancelation",
  "cancelations",
  "cancellation",
  "cancellations"
];
const NO_CANCELLATION_PHRASES = [
  "no canceled sailings",
  "no cancelled sailings",
  "no sailings canceled",
  "no sailings cancelled",
  "no ferry service disruption",
  "no cancellations",
  "no cancelations",
  "will not be canceled",
  "will not be cancelled",
  "not canceled",
  "not cancelled"
];
const ASSERTED_SUSPENSIONS = [
  "route out of service",
  "route is out of service",
  "route may be out of service",
  "route remains out of service",
  "route will be out of service",
  "route will go out of service",
  "route is suspended",
  "route remains suspended",
  "route suspended",
  "route closed",
  "route will close",
  "service suspended",
  "service is suspended",
  "service will be suspended",
  "no ferry service",
  "no sailings"
];
const SUSPENSION_PHRASES = [
  ...ASSERTED_SUSPENSIONS,
  "route closure",
  "route closures",
  "suspension of service"
];
const ASSERTED_TERMINAL_CLOSURES = [
  "terminal closed",
  "terminal is closed",
  "terminal closing early",
  "terminal closes early",
  "terminal to close",
  "terminal will close"
];
const TERMINAL_CLOSURE_PHRASES = [
  ...ASSERTED_TERMINAL_CLOSURES,
  "terminal closure",
  "terminal closures"
];
const ASSERTED_DELAYS = [
  "behind schedule",
  "behind sched",
  "running late",
  "sailing delayed",
  "sailings delayed",
  "departure delayed",
  "departures delayed",
  "departing early",
  "left early"
];
const DELAY_PHRASES = [
  ...ASSERTED_DELAYS,
  "early departure",
  "early departures"
];
const NO_WAIT_PHRASES = ["no extended wait", "no extended traffic wait"];
const CLEARED_QUEUE_PHRASES = ["cleared", "resolved", "ended", "dissipated"];
const QUEUE_PHRASES = [
  "hour wait",
  "hours wait",
  "hr wait",
  "hrs wait",
  "min wait",
  "mins wait",
  "minute wait",
  "minutes wait",
  "vehicle wait",
  "driver wait",
  "traffic wait",
  "vehicle queue",
  "standby",
  "stand by"
];
const VEHICLE_QUEUE_SUBJECTS = [
  "vehicle queue",
  "traffic wait",
  "vehicle wait",
  "driver wait",
  "for drivers",
  "for vehicles",
  "for cars",
  "for motorists",
  "for vehicle traffic"
];
const OTHER_WAIT_SUBJECTS = [
  "shuttle",
  "shuttles",
  "ticketing",
  "ticket",
  "tickets",
  "ticket purchase",
  "ticket purchases",
  "ticket purchasing",
  "foot passengers",
  "walk on passengers",
  "pedestrians",
  "boarding passes"
];
const NON_VEHICLE_WAIT_DESTINATION = new RegExp(
  ` (?:wait|waits|waiting) (?:[a-z0-9]+ ){0,5}(?:for|to) (?:(?:a|an|the) )?(?:(?:buy|purchase|get|board|take) (?:(?:a|an|the) )?)?(?:(?:accessible|accessibility) )?(?:${OTHER_WAIT_SUBJECTS.join("|")}) `
);
const RESTORED_PHRASES = [
  "all clear",
  "back in service",
  "back on schedule",
  "service restored",
  "service has been restored",
  "resumes service",
  "resume service",
  "resumed service",
  "service resumes",
  "service has resumed",
  "service returns to normal",
  "service has returned to normal",
  "sailings reinstated",
  "reopened",
  "returns to service",
  "returning to service",
  "return to service",
  "returned to service",
  "returns to the",
  "remain in service",
  "remains in service",
  "stay in service",
  "stays in service",
  "will be in service",
  "repairs completed",
  "sail as scheduled",
  "no service disruption",
  "regular passenger loading resumes",
  "overhead loading available"
];
const UNRESTORED_PHRASES = [
  "not back in service",
  "not yet back in service",
  "not back on schedule",
  "not yet back on schedule",
  "not return to service",
  "not returning to service",
  "cannot return to service",
  "not resume service",
  "cannot resume service",
  "not been restored",
  "not yet been restored"
];
const NEGATION_PHRASES = [
  "not",
  "never",
  "cannot",
  "can t",
  "won t",
  "doesn t",
  "aren t",
  "unable to",
  "no longer"
];
const PARTICIPATION_PHRASES = [
  "survey",
  "surveys",
  "call center",
  "feedback",
  "opinion group",
  "outreach"
];
const EVENT_PHRASES = [
  "community meeting",
  "open house",
  "public meeting",
  "public comment",
  "festival",
  "parade",
  "bicycle event",
  "bike event",
  "color classic"
];
const EVENT_SUBJECT = `(?:${EVENT_PHRASES.join("|")})`;
const PARTICIPATION_CUE = new RegExp(
  `\\b(?:${PARTICIPATION_PHRASES.join("|")}|(?:join|join us for|attend|invited to|register for|participate in) (?:(?:a|an|the|our|upcoming|next|this) ){0,3}${EVENT_SUBJECT}|${EVENT_SUBJECT} (?:on|about|regarding|to discuss))\\b`
);
const PASSENGER_LOADING_PHRASES = [
  "passenger loading",
  "passenger load",
  "passenger boarding",
  "passengers will load",
  "passengers load",
  "overhead loading",
  "passenger overhead",
  "overhead passenger",
  "use the car deck",
  "via the car deck",
  "passenger loading ramp",
  "boarding ramp"
];
const AMENITY_PHRASES = [
  "restroom",
  "restrooms",
  "washroom",
  "washrooms",
  "parking",
  "website",
  "information booth",
  "network outage",
  "network maintenance",
  "wi fi",
  "wifi",
  "galley",
  "concessions",
  "waiting room",
  "amenities"
];
const FACILITY_RESTRICTIONS = [
  "closed",
  "closure",
  "unavailable",
  "out of service",
  "restricted",
  "limited",
  "no overhead loading",
  "no passenger loading",
  "via the car deck"
];
const ACCESSIBILITY_PHRASES = [
  "accessibility",
  "accessible",
  "ada",
  "elevator",
  "elevators",
  "wheelchair access",
  "accessible access"
];
const PLANNING_PHRASES = [
  "reservation",
  "reservations",
  "ticketing",
  "ticket",
  "tickets",
  "boarding pass",
  "boarding passes",
  "summer schedule",
  "winter schedule",
  "spring schedule",
  "fall schedule",
  "summer sailing schedule",
  "winter sailing schedule",
  "spring sailing schedule",
  "fall sailing schedule",
  "seasonal schedule",
  "holiday schedule",
  "holiday service",
  "veterans day",
  "new year s day",
  "new years day",
  "christmas day",
  "thanksgiving"
];
const ACCESS_RESTRICTIONS = [
  "road closure",
  "bridge closure",
  "lane closure",
  "lane closures",
  "loading restriction",
  "loading restrictions",
  "vehicle restrictions",
  "limited passenger capacity",
  "closed to vehicles",
  "closed to vehicle traffic"
];
const ACCESS_PHRASES = [
  ...ACCESS_RESTRICTIONS,
  "roadway",
  "bike lane",
  "terminal access",
  "vehicle access",
  "vehicle loading",
  "vehicle capacity",
  "section of",
  "intersection work",
  "paving project",
  "construction project"
];
const SERVICE_CHANGE_PHRASES = [
  "service change",
  "service changes",
  "modified service",
  "modified round trip",
  "reduced service",
  "reduced capacity",
  "limited service",
  "additional service",
  "additional sailing",
  "additional sailings",
  "extra sailing",
  "extra sailings",
  "additional kitsap transit",
  "vessel change",
  "vessel changes",
  "replaces",
  "replaced",
  "to replace",
  "will replace",
  "joins the route",
  "operating schedule",
  "boat schedule",
  "boat service",
  "service outlook",
  "service disruptions expected",
  "potential service disruptions"
];
const GENERIC_SERVICE_PHRASES = [
  "adjusted schedule",
  "modified schedule",
  "modified sailing schedule",
  "adjusted interisland schedule",
  "schedule adjustment",
  "schedule adjustments",
  "schedule change",
  "schedule changes"
];
const BOAT_COUNT_PHRASES = [
  "one boat service",
  "1 boat service",
  "two boat service",
  "2 boat service",
  "three boat service",
  "3 boat service",
  "one boat schedule",
  "1 boat schedule",
  "two boat schedule",
  "2 boat schedule",
  "three boat schedule",
  "3 boat schedule",
  "one boat sailing schedule",
  "1 boat sailing schedule",
  "two boat sailing schedule",
  "2 boat sailing schedule",
  "three boat sailing schedule",
  "3 boat sailing schedule"
];
const VESSEL_OUTAGE_PHRASES = ["out of service", "tie up", "ties up"];
const CONTINUING_SERVICE = new RegExp(
  ` (?:route|service|ferry|ferries|vessels?|boats?|sailings?|departures?)(?: \\d+)? (?:(?:will )?(?:(?:still|currently|now) )?(?:(?:continue|continues) to )?(?:operates?|sails?|runs?)|(?:is|are|will be|will continue|continue|continues) (?:(?:still|currently|now) )?(?:operating|sailing|running)|(?:is|are|will be) (?:(?:still|currently|now) )?on (?:(?:a|the) )?(?:${BOAT_COUNT_PHRASES.join("|")})) `,
  "g"
);
const TEMPORARY_RETURN_PHRASES = [
  "return to service for",
  "returns to service for",
  "resume service for",
  "resumes service for"
];
const SPECIFIC_CANCELLATION_PHRASES = [
  "cancels the following",
  "cancel the following",
  "following sailings are canceled",
  "following sailings are cancelled",
  "canceled sailings",
  "cancelled sailings",
  "sailing is canceled",
  "sailing is cancelled",
  "sailing was canceled",
  "sailing was cancelled",
  "sailing has been canceled",
  "sailing has been cancelled",
  "departure is canceled",
  "departure is cancelled",
  "departure was canceled",
  "departure was cancelled",
  "departure has been canceled",
  "departure has been cancelled",
  "departures have been canceled",
  "departures have been cancelled",
  "departures are canceled",
  "departures are cancelled",
  "departures were canceled",
  "departures were cancelled",
  "sailings have been canceled",
  "sailings have been cancelled",
  "sailings were canceled",
  "sailings were cancelled",
  "stop has been canceled",
  "stop has been cancelled"
];
const HISTORICAL_CANCELLATION_PHRASES = [
  "yesterday",
  "last night",
  "previously",
  "during the outage"
];
const SAILING_TIME =
  "(?:\\d{1,2} [0-5]\\d(?: ?[ap] ?m)?|\\d{1,2} ?[ap] ?m|\\d{3,4}(?: ?[ap]m)?)";
const SAILING_NOUN = "(?:sailings?|departures?|roundtrips?|round trips?)";
const SAILING_REFERENCE = new RegExp(`\\b${SAILING_NOUN}\\b`, "g");
const CANCELED_STATUS =
  "(?:is|are|was|were|will be|has been|have been|remain|remains|stay|stays) (?:still )?cancell?ed\\b";
const PASSIVE_SAILING_CANCELLATION = `${SAILING_NOUN} ${CANCELED_STATUS}`;
const TIMED_PASSIVE_CANCELLATION = new RegExp(
  `\\b(?:${SAILING_TIME}|first|last|final) (?:[a-z0-9]+ ){0,5}${PASSIVE_SAILING_CANCELLATION}`
);
const CURRENT_SAILING_DATE =
  "(?:today|tonight|tomorrow|this morning|this afternoon|this evening)";
const DATED_SAILING_SUBJECT = `(?:the )?(?:${SAILING_TIME}(?: ${SAILING_NOUN})?|${SAILING_NOUN})`;
// bind each date to its own departure time within a shared cancellation
const CURRENT_TIMED_CANCELLATION = new RegExp(
  `\\b${CURRENT_SAILING_DATE}(?: s)? ${DATED_SAILING_SUBJECT}(?: (?:and|or) (?:(?:${CURRENT_SAILING_DATE}|yesterday|last night|previously)(?: s)? )?${DATED_SAILING_SUBJECT})* ${CANCELED_STATUS}`
);
const ASSERTED_SAILING_CANCELLATION = new RegExp(
  `\\b(?:${PASSIVE_SAILING_CANCELLATION}|${SAILING_NOUN} cancell?ed|(?:we|wsf) (?:(?:are|is|will|have|has) )?(?:${CANCELLATION_ACTIONS.join("|")}))\\b`
);
const CONDITIONAL_WORDS = ["if", "unless", "whether"];
const UNASSERTED_CANCELLATION =
  /\b(?:not|never|no longer|may|might|could)(?: be)? (?:cancel|cancels|cancell?ed|cancell?ing)\b/;
const VESSEL_CANCELLATION_SCOPE =
  /\ball\s+(?:the\s+)?#\d+\s+(?:[a-z][a-z'-]*\s+)?(?:sailings|departures|roundtrips|round trips)\b/i;
const IMPACT_CLAUSE_BREAK = /[;!?\r\n]+|(?<!\b[ap]\.m)\.(?=\s|$)/gi;
const IMPACT_COORDINATOR = /(,+|\b(?:and|or|while|then|but)\b)/gi;
const IMPACT_TIMELINE =
  /^ (?:yesterday|last night|previously|today|tonight|tomorrow|this morning|this afternoon|now|no longer)\b/;
const ACCESS_QUANTIFIERS =
  "(?:(?:all|any|both|the) )?(?:(?:other|remaining) )?";
const VEHICLE_CLOSURE = new RegExp(
  `^(?:early )?to (?:only )?${ACCESS_QUANTIFIERS}(?:(?!(?:and|or|as|to|for|in|on|with|passengers?|riders?|pedestrians?)\\b)[a-z0-9]+ ){0,3}(?:vehicle traffic|vehicles?)\\b`
);
const PASSENGER_SUBJECT =
  "(?:foot passengers?|walk on(?: passengers?| riders?|s)?|passengers|pedestrians?)";
const PASSENGER_REFERENCE = new RegExp(`\\b${PASSENGER_SUBJECT}\\b`);
const PASSENGER_CLOSURE_SUBJECT = new RegExp(
  `^ (?:to )?${ACCESS_QUANTIFIERS}${PASSENGER_SUBJECT}\\b`
);
const PASSENGER_ACCESS_LABEL = `(?:(?:foot(?: passenger)?|pedestrian|walk on|passenger) (?:access|entry|boarding)|(?:access|entry|boarding) for ${ACCESS_QUANTIFIERS}${PASSENGER_SUBJECT})`;
const PASSENGER_ACCESS_REFERENCE = new RegExp(
  `\\b${PASSENGER_ACCESS_LABEL}\\b`
);
const ACCESS_ADVERBS = "(?:(?:still|also|now|currently|freely|normally) )*";
const ACCESS_ACTION = "(?:enter|board|access|load|walk on)";
const PASSENGER_PERMISSION = new RegExp(
  `^ (?:(?:can|may|will) ${ACCESS_ADVERBS}(?:continue to )?${ACCESS_ACTION}\\b|(?:are|remain) ${ACCESS_ADVERBS}(?:allowed|permitted|able)(?: to ${ACCESS_ACTION}\\b| $))`
);
const AFFIRMATIVE_PASSENGER_ACCESS = new RegExp(
  `^ (?:there (?:is|remains) ${ACCESS_ADVERBS}${PASSENGER_ACCESS_LABEL}|${PASSENGER_ACCESS_LABEL} (?:is|remains|stays) ${ACCESS_ADVERBS}(?:available|open|unaffected|permitted))\\b`
);
const PASSENGER_INSTRUCTION =
  /^ (?:(?:must|should|are required to) (?:show|bring|carry|present)|are not required to)\b/;
const CLOSURE_COORDINATOR = / (?:and|or|as well as|but|while|then) /;
const FACILITY_LOCATION =
  /\b(?:at|inside|in|near|within)(?: (?!and\b|or\b)[a-z0-9]+){0,5}$/;

// match complete ascii phrases across punctuation and spacing
const impactWords = (text: string): string =>
  ` ${text
    .replace(/([A-Za-z])(?=[0-9])/g, "$1 ")
    .replace(/[^A-Za-z0-9]+/g, " ")
    .trim()
    .toLowerCase()} `;

// test for one complete phrase
const hasImpactPhrase = (words: string, phrases: readonly string[]): boolean =>
  phrases.some((phrase) => words.includes(` ${phrase} `));

// identify completed impacts before separating joined statements
const hasImpactPredicate = (text: string): boolean => {
  const words = impactWords(text);
  return (
    hasImpactPhrase(words, CANCELLATION_WORDS) ||
    hasImpactPhrase(words, QUEUE_PHRASES) ||
    hasImpactPhrase(words, SUSPENSION_PHRASES) ||
    hasImpactPhrase(words, TERMINAL_CLOSURE_PHRASES)
  );
};

// require an assertion before separating a new impact from outreach topics
const hasAssertedDisruption = (words: string): boolean =>
  ASSERTED_SAILING_CANCELLATION.test(words) ||
  hasImpactPhrase(words, ASSERTED_TERMINAL_CLOSURES) ||
  hasImpactPhrase(words, ASSERTED_SUSPENSIONS) ||
  hasImpactPhrase(words, ASSERTED_DELAYS) ||
  /^ (?:now )?(?:a )?\d+ (?:minutes?|mins?|hours?|hrs?) wait\b/.test(words);

// recognize passenger access statements independently of noun order
const discussesPassengerAccess = (words: string): boolean =>
  PASSENGER_CLOSURE_SUBJECT.test(words) ||
  PASSENGER_ACCESS_REFERENCE.test(words) ||
  (PASSENGER_REFERENCE.test(words) &&
    hasImpactPhrase(words, ["access", "entry", "enter", "board", "load"]));

// keep joined impacts separate while retaining time lists and shared subjects
const splitJoinedImpacts = (clause: string): string[] => {
  const parts = clause.split(IMPACT_COORDINATOR);
  const predicates = parts.map(
    (part, index) => index % 2 === 0 && hasImpactPredicate(part)
  );
  const units: string[] = [];
  let unit = parts[0];
  let complete = predicates[0];
  let remaining = predicates.slice(1).filter(Boolean).length;
  // preserve conjunctions when they connect nouns or times within one impact
  for (let index = 1; index < parts.length; index += 2) {
    const following = parts[index + 1];
    const followingWords = impactWords(following);
    const nextComplete = predicates[index + 1];
    const unitWords = impactWords(unit);
    const topic = PARTICIPATION_CUE.test(unitWords);
    const coordinator = parts[index].toLowerCase();
    const contrast = coordinator === "but";
    const conditional = /^ (?:only )?(?:if|unless|whether)\b/.test(
      followingWords
    );
    const comma =
      coordinator.startsWith(",") &&
      !/^ (?:if|unless|whether)\b/.test(unitWords);
    const accessWords = following.trim()
      ? followingWords
      : impactWords(parts[index + 3] ?? "");
    const closureQualifier =
      discussesPassengerAccess(accessWords) &&
      terminalClosureScope(unitWords) === "vehicles";
    remaining -= Number(nextComplete);
    // topic lists stay together until a separate disruption is asserted
    if (
      !closureQualifier &&
      !conditional &&
      (contrast ||
        (topic
          ? hasAssertedDisruption(followingWords)
          : comma ||
            (complete &&
              (nextComplete ||
                (remaining > 0 && IMPACT_TIMELINE.test(followingWords))))))
    ) {
      units.push(unit);
      unit = following;
      complete = nextComplete;
    } else {
      unit += parts[index] + following;
      complete ||= nextComplete;
    }
  }
  units.push(unit);
  return units;
};

// share status boundaries with the alert classifier and wait summary
const impactUnits = (value: string): string[] =>
  value.split(IMPACT_CLAUSE_BREAK).flatMap(splitJoinedImpacts);

// find qualifying words close enough to modify the same status phrase
const qualifiesImpact = (
  words: string,
  phrases: readonly string[],
  qualifiers: readonly string[]
): boolean =>
  phrases.some((phrase) =>
    words
      .split(` ${phrase} `)
      .slice(0, -1)
      .some((before) =>
        hasImpactPhrase(
          ` ${before.split(" ").slice(-5).join(" ")} `,
          qualifiers
        )
      )
  );

// detect unresolved status within the same clause
const negatesImpact = (words: string, phrases: readonly string[]): boolean =>
  qualifiesImpact(words, phrases, NEGATION_PHRASES);

// distinguish waits for passengers or ticketing from vehicle queues
const isNonVehicleWait = (words: string): boolean =>
  !hasImpactPhrase(words, VEHICLE_QUEUE_SUBJECTS) &&
  (NON_VEHICLE_WAIT_DESTINATION.test(words) ||
    OTHER_WAIT_SUBJECTS.some((subject) =>
      hasImpactPhrase(words, [`${subject} wait`, `${subject} service wait`])
    ));

// recognize explicit recovery of a queue in its own clause
const queueHasCleared = (words: string): boolean =>
  hasImpactPhrase(words, NO_WAIT_PHRASES) ||
  qualifiesImpact(words, QUEUE_PHRASES, ["no longer"]) ||
  (hasImpactPhrase(words, QUEUE_PHRASES) &&
    hasImpactPhrase(words, CLEARED_QUEUE_PHRASES) &&
    !negatesImpact(words, CLEARED_QUEUE_PHRASES));

// preserve each measurement's original text, subject, and current status
const assessWait = (
  text: string,
  words = precedingImpactWords(impactWords(text)),
  measured = WAIT_NUMBER_HOURS_MATCH.test(text) ||
    WAIT_SPELL_HOURS_MATCH.test(text) ||
    WAIT_MINUTES_MATCH.test(text)
) => {
  const other = isNonVehicleWait(words);
  const vehicle = hasImpactPhrase(words, VEHICLE_QUEUE_SUBJECTS)
    ? "vehicle"
    : undefined;
  return {
    text,
    measured,
    queue: other || hasImpactPhrase(words, QUEUE_PHRASES),
    subject: other ? "other" : vehicle,
    cleared: queueHasCleared(words)
  };
};

// interpret an omitted wait noun only in a coordinated measurement
const assessEllipticalWait = (text: string) => {
  const match = precedingImpactWords(impactWords(text)).match(ELLIPTICAL_WAIT);
  // require a duration and an optional queue destination or clearance
  if (!match) {
    return undefined;
  }
  const [, status, amount, suffix] = match;
  const wait = assessWait(text, ` ${status}${amount} wait${suffix} `, true);
  return !suffix ||
    (/^ (?:for|to)\b/.test(suffix) && wait.subject) ||
    ELLIPTICAL_CLEARANCE.test(suffix)
    ? wait
    : undefined;
};

// a coordinated duration can inherit a queue subject without inheriting its status
const waitImpacts = (value: string) =>
  impactUnits(value).flatMap((chunk) => {
    const parts = chunk
      .split(IMPACT_COORDINATOR)
      .filter((_, index) => index % 2 === 0);
    const waits = parts.map((part) => assessWait(part.trim()));
    const anchor = waits.find((wait) => wait.queue && wait.measured);
    const elliptical = parts.map((part) => assessEllipticalWait(part.trim()));
    // keep the original clause unless its labels anchor a shared measurement
    if (!anchor || !elliptical.some(Boolean)) {
      return [assessWait(chunk.trim())];
    }
    let subject = anchor.subject ?? "vehicle";
    return waits.map((wait, index) => {
      const item = elliptical[index] ?? wait;
      // each explicit measurement can establish a different queue subject
      if (item.queue && item.measured) {
        subject = item.subject ?? subject;
      }
      return { ...item, subject };
    });
  });

// distinguish cancellations from explicitly cleared sailings
const activeImpactWords = (words: string): string => {
  let active = words;
  // remove only the matching statement of no cancellations
  for (const phrase of [...NO_CANCELLATION_PHRASES, ...NO_WAIT_PHRASES]) {
    active = active.split(` ${phrase} `).join(" ");
  }
  return active;
};

// a passenger access statement must affirm entry before a vehicle-only downgrade
const passengerAccessUnresolved = (tail: string): boolean =>
  tail.split(CLOSURE_COORDINATOR).some((part) => {
    const words = ` ${part.trim()} `;
    // unrelated travel details and affirmative access leave the scope as vehicle-only
    if (
      !discussesPassengerAccess(words) ||
      AFFIRMATIVE_PASSENGER_ACCESS.test(words)
    ) {
      return false;
    }
    const subject = words.match(PASSENGER_CLOSURE_SUBJECT)?.[0];
    const status = subject ? words.slice(subject.length) : "";
    return (
      !PASSENGER_PERMISSION.test(status) && !PASSENGER_INSTRUCTION.test(status)
    );
  });

// resolve the affected travelers for each terminal closure
const terminalClosureScope = (
  words: string
): "full" | "vehicles" | undefined => {
  let scope: "vehicles" | undefined;
  // recognize the broadest stated closure in this clause
  for (const phrase of TERMINAL_CLOSURE_PHRASES) {
    const marker = ` ${phrase} `;
    // inspect each closure independently when a title contains more than one
    for (
      let index = words.indexOf(marker);
      index >= 0;
      index = words.indexOf(marker, index + 1)
    ) {
      const before = `${words.slice(0, index)} `;
      const after = words.slice(index + marker.length);
      const facilitySubject =
        FACILITY_LOCATION.test(before.trim()) &&
        (hasImpactPhrase(before, AMENITY_PHRASES) ||
          hasImpactPhrase(before, PASSENGER_LOADING_PHRASES));
      // an amenity at the terminal does not close the terminal itself
      if (facilitySubject) {
        continue;
      }
      const vehicles = after.match(VEHICLE_CLOSURE)?.[0];
      // a closure without a vehicle qualifier affects all travelers
      if (!vehicles) {
        return "full";
      }
      const remainder = after.slice(vehicles.length);
      // unresolved or denied passenger access keeps the closure high
      if (passengerAccessUnresolved(remainder)) {
        return "full";
      }
      scope = "vehicles";
    }
  }
  return scope;
};

// preserve route suspensions and closures of whole terminals
const mentionsSuspension = (words: string): boolean =>
  hasImpactPhrase(words, SUSPENSION_PHRASES) ||
  terminalClosureScope(words) === "full";

// require evidence of continuing service within an affirmative clause
const mentionsContinuingService = (words: string): boolean =>
  !hasImpactPhrase(words, CONDITIONAL_WORDS) &&
  Array.from(words.matchAll(CONTINUING_SERVICE)).some((match) => {
    const before = ` ${words.slice(0, match.index).split(" ").slice(-5).join(" ")} `;
    return !hasImpactPhrase(before, NEGATION_PHRASES);
  });

// recognize asserted trip cancellations across active and passive phrasing
const mentionsSpecificCancellation = (words: string): boolean => {
  const active = activeImpactWords(words);
  // only current, asserted cancellations override continued service
  if (!mentionsAssertedCancellation(active)) {
    return false;
  }
  return (
    hasImpactPhrase(active, SPECIFIC_CANCELLATION_PHRASES) ||
    TIMED_PASSIVE_CANCELLATION.test(active) ||
    CURRENT_TIMED_CANCELLATION.test(active) ||
    (hasImpactPhrase(active, CANCELLATION_ACTIONS) &&
      Boolean(active.match(SAILING_REFERENCE)))
  );
};

// require explicit retrospective language before excluding a cancellation
const mentionsCurrentCancellation = (words: string): boolean =>
  hasImpactPhrase(words, CANCELLATION_WORDS) &&
  (!hasImpactPhrase(words, HISTORICAL_CANCELLATION_PHRASES) ||
    CURRENT_TIMED_CANCELLATION.test(words));

// keep conditional, possible, and negated cancellations out of confirmed impacts
const mentionsAssertedCancellation = (words: string): boolean =>
  mentionsCurrentCancellation(words) &&
  !hasImpactPhrase(words, CONDITIONAL_WORDS) &&
  !UNASSERTED_CANCELLATION.test(words);

// keep a numbered vessel's canceled trips scoped to that vessel
const isVesselCancellationScope = (text: string, words: string): boolean =>
  VESSEL_CANCELLATION_SCOPE.test(text) &&
  words.match(SAILING_REFERENCE)?.length === 1 &&
  !TIMED_PASSIVE_CANCELLATION.test(words);

// require both a facility or loading subject and a restriction
const mentionsFacilityRestriction = (words: string): boolean =>
  (hasImpactPhrase(words, AMENITY_PHRASES) ||
    hasImpactPhrase(words, PASSENGER_LOADING_PHRASES)) &&
  hasImpactPhrase(words, FACILITY_RESTRICTIONS);

// distinguish a complete advisory from an access topic alone
const mentionsAdvisoryRestriction = (words: string): boolean =>
  mentionsFacilityRestriction(words) ||
  terminalClosureScope(words) === "vehicles" ||
  hasImpactPhrase(words, ACCESS_RESTRICTIONS) ||
  (hasImpactPhrase(words, ACCESS_PHRASES) &&
    hasImpactPhrase(words, FACILITY_RESTRICTIONS));

// remove outreach topics before evaluating asserted disruptions
const precedingImpactWords = (words: string): string => {
  const cue = words.search(PARTICIPATION_CUE);
  return cue < 0 ? words : `${words.slice(0, cue).trimEnd()} `;
};

// nominal subjects in a participation title do not assert a disruption
const assertedDisruptionWords = (words: string): string => {
  const preceding = precedingImpactWords(words);
  return preceding === words || hasAssertedDisruption(preceding)
    ? preceding
    : " ";
};

// a complete impact before the first outreach cue makes outreach incidental
const hasPrimaryImpact = (words: string): boolean =>
  mentionsAdvisoryRestriction(words) ||
  mentionsSuspension(words) ||
  mentionsSpecificCancellation(words) ||
  hasImpactPhrase(words, DELAY_PHRASES);

// check the first outreach cue against the preceding impact units
const mentionsPrimaryParticipation = (clauses: readonly string[]): boolean => {
  // consider each preceding clause before checking the cue's own prefix
  for (const clause of clauses) {
    const cue = clause.search(PARTICIPATION_CUE);
    // later topics do not change the purpose already stated
    if (cue >= 0) {
      const preceding = precedingImpactWords(clause);
      return (
        !mentionsAdvisoryRestriction(preceding) &&
        !hasAssertedDisruption(preceding)
      );
    }
    // a complete earlier restriction makes later participation incidental
    if (hasPrimaryImpact(clause)) {
      return false;
    }
  }
  return false;
};

// classify bulletin impact by rider facing purpose
export const classifyBulletinLevel = ({
  title,
  bodyText,
  bodyHTML
}: BulletinInput): Level => {
  const words = impactWords(title);
  const clauses = impactUnits(title).map(impactWords);
  const asserted = clauses.map(precedingImpactWords);
  const amenities = hasImpactPhrase(words, AMENITY_PHRASES);
  const access = hasImpactPhrase(words, ACCESS_PHRASES);
  const passengerLoading = hasImpactPhrase(words, PASSENGER_LOADING_PHRASES);
  const accessibility = hasImpactPhrase(words, ACCESSIBILITY_PHRASES);
  const event = hasImpactPhrase(words, EVENT_PHRASES);
  const participation = mentionsPrimaryParticipation(clauses);
  const waits = waitImpacts(title);
  const nonVehicleWait = waits.some(
    (wait) => wait.queue && wait.subject === "other" && !wait.cleared
  );
  const planning = hasImpactPhrase(words, PLANNING_PHRASES);
  // retain explicit active impacts in mixed titles
  if (
    clauses.some((clause) => {
      const active = activeImpactWords(assertedDisruptionWords(clause));
      const sailingCancellation =
        mentionsCurrentCancellation(active) &&
        ((!participation && !event && !planning) ||
          hasImpactPhrase(active, [
            "sailing",
            "sailings",
            "departure",
            "departures",
            "roundtrip",
            "round trip"
          ]));
      return (
        sailingCancellation ||
        mentionsSuspension(active) ||
        hasImpactPhrase(active, DELAY_PHRASES)
      );
    })
  ) {
    return Level.HIGH;
  }
  // retain queue impact even when a boarding pass is mentioned
  if (
    waits.some(
      (wait) => wait.queue && wait.subject !== "other" && !wait.cleared
    )
  ) {
    return Level.HIGH;
  }
  const boatCount = hasImpactPhrase(words, BOAT_COUNT_PHRASES);
  const partialService = hasImpactPhrase(words, [
    "one boat service",
    "1 boat service",
    "reduced service",
    "limited service",
    "reduced capacity",
    "reduced passenger capacity"
  ]);
  const temporaryReturn =
    hasImpactPhrase(words, TEMPORARY_RETURN_PHRASES) &&
    hasImpactPhrase(words, [
      "roundtrip",
      "roundtrips",
      "round trip",
      "round trips"
    ]);
  const reassignment =
    hasImpactPhrase(words, ["move to"]) && hasImpactPhrase(words, ["position"]);
  const stillOut = clauses.some(
    (clause) =>
      hasImpactPhrase(clause, UNRESTORED_PHRASES) ||
      negatesImpact(clause, RESTORED_PHRASES)
  );
  const loadingRestricted =
    passengerLoading &&
    hasImpactPhrase(words, [
      "unavailable",
      "out of service",
      "no overhead loading",
      "no passenger loading",
      "via the car deck"
    ]);
  // allow active facility restrictions to survive an unrelated clear status
  const facilityRestricted = asserted.some(mentionsFacilityRestriction);
  const vehicleClosure = asserted.some(
    (clause) => terminalClosureScope(clause) === "vehicles"
  );
  const restoration =
    hasImpactPhrase(words, RESTORED_PHRASES) ||
    hasImpactPhrase(words, NO_CANCELLATION_PHRASES) ||
    hasImpactPhrase(words, NO_WAIT_PHRASES) ||
    (boatCount && hasImpactPhrase(words, ["returns to", "return to"])) ||
    clauses.some(queueHasCleared);
  // hide resolved notices with no ongoing reduction in the title
  if (
    restoration &&
    !stillOut &&
    !loadingRestricted &&
    !facilityRestricted &&
    !nonVehicleWait &&
    !vehicleClosure &&
    !partialService &&
    !temporaryReturn &&
    !reassignment
  ) {
    return Level.LOW;
  }
  // keep participation notices hidden when they only name travel topics
  if (participation) {
    return Level.LOW;
  }
  // keep actionable restrictions and nonvehicle waits visible alongside event labels
  if (access || vehicleClosure || facilityRestricted || nonVehicleWait) {
    return Level.INFO;
  }
  // hide event notices without an actionable service restriction
  if (event) {
    return Level.LOW;
  }
  // honor a clear service change without promoting background context
  if (
    boatCount ||
    partialService ||
    reassignment ||
    temporaryReturn ||
    hasImpactPhrase(words, SERVICE_CHANGE_PHRASES)
  ) {
    return Level.INFO;
  }
  // distinguish loading and facilities from a generic accessibility label
  if (passengerLoading || amenities) {
    return Level.INFO;
  }
  // hide accessibility notices with no passenger loading cue
  if (accessibility) {
    return Level.LOW;
  }
  // keep planning notices visible as advisories
  if (planning) {
    return Level.INFO;
  }
  const genericUpdate = hasImpactPhrase(words, GENERIC_SERVICE_PHRASES);
  const serviceSummary = hasImpactPhrase(words, ["service update"]);
  const vesselOutage = hasImpactPhrase(words, VESSEL_OUTAGE_PHRASES);
  // clarify route impacts when a vague title needs the details
  if (genericUpdate || vesselOutage || serviceSummary) {
    const detailText = bulletinBodyText({ title, bodyText, bodyHTML });
    const detailClauses = impactUnits(detailText);
    const continues = detailClauses.some((clause) =>
      mentionsContinuingService(precedingImpactWords(impactWords(clause)))
    );
    // preserve specifically canceled sailings and suspensions
    if (
      detailClauses.some((clause) => {
        const active = activeImpactWords(
          assertedDisruptionWords(impactWords(clause))
        );
        return (
          mentionsSuspension(active) ||
          (mentionsSpecificCancellation(active) &&
            !(continues && isVesselCancellationScope(clause, active))) ||
          ((serviceSummary || (vesselOutage && !continues)) &&
            mentionsAssertedCancellation(active))
        );
      })
    ) {
      return Level.HIGH;
    }
    // downgrade only a stated service change or confirmed continuing service
    if (genericUpdate || continues) {
      return Level.INFO;
    }
  }
  // confirm a malformed restoration title with the direct body update
  if (
    !stillOut &&
    hasImpactPhrase(words, ["to service with"]) &&
    hasImpactPhrase(
      impactWords(bulletinBodyText({ title, bodyText, bodyHTML })),
      ["return to service with"]
    )
  ) {
    return Level.LOW;
  }
  return Level.HIGH;
};

// strip html tags
const stripHtml = (value: string): string => value.replace(/<[^>]*>/g, " ");

// searchable chunks
const getSearchableChunks = ({
  bodyHTML = "",
  bodyText = "",
  title
}: BulletinInput): string[] => {
  const combinedText = `${title}. ${bodyText}. ${stripHtml(bodyHTML)}`;
  return combinedText
    .split(SENTENCE_SPLIT_MATCH)
    .map((chunk) => chunk.trim())
    .filter(Boolean);
};

// delay alert detection
export const isDelayBulletin = (bulletin: BulletinInput): boolean => {
  return getSearchableChunks(bulletin).some((chunk) => {
    // direct vessel status
    if (RUNNING_LATE_MATCH.test(chunk)) {
      return true;
    }
    return DELAY_ALERT_MATCH.test(chunk) && SAILING_CONTEXT_MATCH.test(chunk);
  });
};

// tidal cancellation alert detection
export const isTidalCancellationBulletin = (
  bulletin: BulletinInput
): boolean => {
  return getSearchableChunks(bulletin).some((chunk) => {
    return (
      TIDAL_CANCELLATION_MATCH.test(chunk) && TIDE_CONTEXT_MATCH.test(chunk)
    );
  });
};

// select current vehicle waits for the notification channel and footer
export const getWaitTimeBulletinChunks = (
  bulletin: BulletinInput
): string[] => {
  const text = `${bulletin.title}\n${bulletinBodyText(bulletin)}`;
  return waitImpacts(text)
    .filter(
      (wait) =>
        wait.queue && wait.measured && wait.subject !== "other" && !wait.cleared
    )
    .map((wait) => wait.text);
};

// recognize a current vehicle wait in any bulletin clause
export const isWaitTimeBulletin = (bulletin: BulletinInput): boolean =>
  getWaitTimeBulletinChunks(bulletin).length > 0;

// exclude app-managed alerts and opinion-group promotions
export const isSuppressedBulletin = (bulletin: BulletinInput): boolean => {
  return (
    FERRY_RIDERS_OPINION_GROUP_MATCH.test(
      getSearchableChunks(bulletin).join(" ")
    ) ||
    isDelayBulletin(bulletin) ||
    isTidalCancellationBulletin(bulletin)
  );
};
const HTML_ENTITIES: Record<string, string> = {
  amp: "&",
  apos: "'",
  quot: '"',
  lt: "<",
  gt: ">",
  nbsp: "\u00a0",
  nonbreakingspace: "\u00a0",
  ensp: "\u2002",
  emsp: "\u2003",
  emsp13: "\u2004",
  emsp14: "\u2005",
  numsp: "\u2007",
  puncsp: "\u2008",
  thinsp: "\u2009",
  thinspace: "\u2009",
  hairsp: "\u200a",
  verythinspace: "\u200a",
  mediumspace: "\u205f",
  thickspace: "\u205f\u200a",
  zerowidthspace: "\u200b",
  negativemediumspace: "\u200b",
  negativethickspace: "\u200b",
  negativethinspace: "\u200b",
  negativeverythinspace: "\u200b",
  nobreak: "\u2060",
  tab: " ",
  newline: " ",
  zwj: "\u200d",
  zwnj: "\u200c",
  lrm: "\u200e",
  rlm: "\u200f",
  ndash: "–",
  mdash: "—",
  horbar: "―",
  dash: "‐",
  hyphen: "‐",
  shy: "\u00ad",
  period: ".",
  colon: ":",
  semi: ";",
  comma: ",",
  excl: "!",
  quest: "?",
  hellip: "…",
  mldr: "…",
  sol: "/",
  bsol: "\\",
  lsquo: "‘",
  opencurlyquote: "‘",
  rsquo: "’",
  closecurlyquote: "’",
  ldquo: "“",
  opencurlydoublequote: "“",
  rdquo: "”",
  closecurlydoublequote: "”",
  lpar: "(",
  rpar: ")",
  lbrack: "[",
  rbrack: "]",
  frac12: "½"
};

// recover visible text from the html fallback without using a browser parser
export const normalizeBulletinHtml = (html: string): string =>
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
    .replace(
      /&(#(?:x[\da-f]+|\d+));?|&([a-z][a-z0-9]*);/gi,
      (entity, code: string | undefined, name: string | undefined) => {
        // decode common text and space entities
        if (!code) {
          const key = name?.toLowerCase() ?? "";
          return Object.prototype.hasOwnProperty.call(HTML_ENTITIES, key)
            ? HTML_ENTITIES[key]
            : entity;
        }
        const hex = code[1].toLowerCase() === "x";
        const point = Number.parseInt(code.slice(hex ? 2 : 1), hex ? 16 : 10);
        // align inline control whitespace with the canonical formatter
        if (point === 9 || point === 10 || point === 12 || point === 13) {
          return " ";
        }
        return point > 0 &&
          point <= 0x10ffff &&
          (point < 0xd800 || point > 0xdfff)
          ? String.fromCodePoint(point)
          : entity;
      }
    )
    .replace(/(?:[ \t]*\n[ \t]*)+/g, "\n")
    .trim();

// recover the same visible body for cached notices on server and browser
const bulletinBodyText = ({ bodyHTML, bodyText }: BulletinInput): string =>
  bodyText?.trim() ? bodyText : normalizeBulletinHtml(bodyHTML ?? "");

// apply current impact rules to saved and provider bulletins before display
export const getVisibleBulletins = (
  bulletins: readonly Bulletin[]
): Bulletin[] =>
  bulletins
    // preserve hidden notices whose source prefix was removed
    .filter((bulletin) => bulletin.level !== Level.LOW)
    .map((bulletin) => {
      const bodyText = bulletinBodyText(bulletin);
      return {
        ...bulletin,
        bodyHTML: bulletin.bodyHTML ?? "",
        bodyText,
        routePrefix: bulletin.routePrefix ?? "All",
        level: classifyBulletinLevel({ title: bulletin.title, bodyText })
      };
    })
    .filter(
      (bulletin) =>
        bulletin.level !== Level.LOW && !isSuppressedBulletin(bulletin)
    );

interface BulletinFeed {
  readonly bulletins?: readonly Bulletin[];
}

// merge route feeds and retain one card per distinct notice
export const getRouteBulletins = (
  terminal: BulletinFeed,
  mate: BulletinFeed | null = null
): Bulletin[] => {
  const byNotice = new Map<string, Bulletin>();
  const notices = getVisibleBulletins([
    ...(terminal.bulletins ?? []),
    ...(mate?.bulletins ?? [])
  ]);
  // identify duplicate provider notices independent of terminal and date
  for (const bulletin of notices) {
    const key = [bulletin.level, bulletin.title, bulletin.bodyText]
      .map((value) => value.replace(/\s+/g, " ").trim().toLowerCase())
      .join(":");
    const prior = byNotice.get(key);
    // keep the freshest copy when both terminals report the same notice
    if (!prior || bulletin.date > prior.date) {
      byNotice.set(key, bulletin);
    }
  }
  return Array.from(byNotice.values()).sort(
    (left, right) => right.date - left.date
  );
};
