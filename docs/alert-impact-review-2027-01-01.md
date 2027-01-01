# Historical WSF high impact alert review

Reviewed January 1, 2027, using a read-only snapshot of the development
database's persisted `Bulletins` table. This content review informed the impact
and visibility policy selected later on January 1, documented below.

## Sample and counting

- The archive contains 2,315 records dated June 11, 2026 through January 1,
  2027. Of those, 2,180 have stored `level = high`.
- Those high records contain 531 distinct text versions after matching
  `rawTitle` and `bodyText`, ignoring case and repeated whitespace. This merges
  terminal copies and identical reissues, but keeps edited messages separate.
- Including the issue timestamp produces 639 dated text versions. Neither
  number is a count of unique operational incidents.
- Of the 531 text versions, 73 have stored `ignoreAll = true`, representing
  334 database rows. The other 458 represent 1,846 rows. A false stored flag
  does not prove a message appeared in the app: the client also recomputes
  suppression, and historical code and freshness differ.
- These are stored historical labels, not labels recalculated with today's
  classifier. The review does not rewrite historical records or send alerts.

The [review CSV](alert-impact-review-2027-01-01.csv) lists every text version,
its primary category, original title, first and last issue times, terminal IDs,
and represented row counts, plus the selected category and impact. Separate versions can share a title when their
bodies differ. Category assignments were reviewed against titles and bodies;
they are analysis labels rather than new automated matching rules.

## Categories

Each version has one primary category. Mixed notices are assigned by the most
consequential stated passenger effect; for example, a vessel outage naming
canceled sailings is categorized as cancellations. Restored facilities are
categorized with other all-clear updates.

| Primary category | Text versions | Stored suppressed | Example | Selected treatment |
| --- | ---: | ---: | --- | --- |
| Sailing delays and early departures | 132 | 18 | Chelan running 30 minutes behind schedule | High impact; existing app-managed suppression still applies. |
| Cancellations and specific sailings at risk | 106 | 34 | Shaw 7:05 a.m. and Lopez 7:35 a.m. canceled | High impact; distinguish confirmed from possible cancellations. |
| Service restored or all clear | 81 | 6 | Full Mukilteo–Clinton service restored at 6 a.m. | Hidden. |
| Route, terminal or segment suspension | 53 | 5 | Edmonds–Kingston suspended overnight for railroad work | High impact. |
| Reduced, modified or additional service | 48 | 5 | Two-boat schedule with an unscheduled third vessel | Advisory. |
| Terminal or roadway access and loading limits | 25 | 1 | Orcas vehicle length and weight restrictions | Advisory. |
| Vehicle queues and standby | 24 | 0 | Three-hour wait at Clinton | High impact. |
| Accessibility and passenger loading | 18 | 1 | Kingston overhead passenger ramp out of service | Accessibility hidden; passenger loading and restroom notices Advisory. |
| Facilities and amenities | 16 | 0 | Clinton restrooms unavailable; portable restrooms available | Advisory. |
| Reservations, tickets and boarding passes | 14 | 0 | Winter reservation release postponed | Advisory. |
| Outreach and event notices | 8 | 3 | Ferry Riders Opinion Group invitation | Hidden. |
| Seasonal and holiday schedules | 6 | 0 | New Year's Day service reminder | Advisory. |
| **Total** | **531** | **73** | | |

## What the historical labels missed

The classifier defaults to high. Consequently, 81 all-clear versions and 44
versions about amenities, ticketing, outreach or seasonal schedules also carry
that label. Those categories should not all imply an active severe disruption.
Conversely, an accessibility problem can be critical for an affected rider even
if it matches an advisory keyword.

The archive includes high-labeled information-booth hours, a public Wi-Fi
launch, feedback requests, reservation-release announcements, and ordinary
holiday reminders. It also includes elevator outages with capitalized
`Elevator`, because advisory matching is case-sensitive.

## Selected impact and visibility policy

The shared TypeScript classifier and Rust counterpart apply the following
category policy, matching words without regard to case or ordinary punctuation:

| Selected category | Classification |
| --- | --- |
| Service restored or all clear | Hidden (`low`) |
| Reduced, modified or additional service | Advisory (`info`) |
| Roadway access and loading restrictions | Advisory (`info`) |
| Accessibility, including elevator notices | Hidden (`low`) |
| Passenger loading | Advisory (`info`) |
| Facilities and amenities | Advisory (`info`) |
| Reservations, tickets and boarding passes | Advisory (`info`) |
| Outreach and events | Hidden (`low`) |
| Seasonal and holiday schedules | Advisory (`info`) |
| Specific cancellations, suspensions, sailing delays and vehicle queues | High impact (`high`) |

Passenger loading and restroom/facility notices remain advisories even if they
have an ADA prefix. Elevator notices remain hidden even if the body mentions
the car deck or a restroom as an alternative. Titles determine the primary
purpose; body text helps resolve vague service-change or vessel-outage titles.
Explicit reduced-boat service is advisory even if the body explains the lost
departures. A direct cancellation or suspension remains high impact. A clear
restoration title resolves an earlier disruption described in its body; mixed
titles that still announce an active disruption remain high impact. Unknown
or ambiguous impacts default to high rather than disappearing.

The historical audit had six primary-category assignments clarified during review.
Version 186's vessel-outage notice explicitly lists canceled sailings and is
treated as cancellations. Version 207 describes a vessel outage without affirming remaining service and stays conservatively high. Versions 293, 448, 449 and 450 explicitly announce
one-boat service and are treated as reduced service. The CSV retains the
original category alongside the selected category; the regression fixture
records the reason for each correction. Of the original 18 combined
accessibility/loading versions, eight concern passenger loading, nine concern
elevators, and one concerns restrooms.

Across the 531 reviewed versions, the selected policy yields 98 hidden, 120
advisory and 313 high impact classifications. These counts precede the existing
independent delay, tidal-cancellation and opinion-group suppression rules.
All 531 examples are retained in `tests/fixtures/bulletin-impact-history.json`
as regression evidence. Matching uses general phrases, not historical title
whitelists or a runtime lookup of the archive.

Both browser and initial server-rendered pages reclassify cached payloads before
filtering and counting them, including the footer notice. Hidden does not mean
an absence of an accessibility problem or service disruption. The existing
high-only WSF push eligibility rule remains unchanged: newly hidden or advisory
notices no longer qualify for those pushes. Historical database values are not
rewritten by this change.

## Evidence and limits

- Snapshot query: `SELECT id, "terminalId", title, "rawTitle", "bodyText", date,
  level, "ignoreAll", "firstSeenAt", "lastSeenAt", "inactiveAt" FROM "Bulletins"
  ORDER BY date DESC, id`, inside `BEGIN READ ONLY` followed by `ROLLBACK`.
- Source classification: `server/models/Bulletin.ts`,
  `rust/src/jobs/wsf_bulletin_cache.rs`.
- Display filtering and ordering: `client/lib/bulletins.ts`,
  `shared/lib/bulletins.ts`, `client/components/RouteAlertsList.tsx`.
- This is the available development archive, not a verified complete production
  history. It covers persisted WSF bulletins, not historical NWS advisories.
- Archive endpoints: June 11, 2026 at 15:52:50 PDT through January 1, 2027
  at 07:26:25 PST.
