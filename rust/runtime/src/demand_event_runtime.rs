//! Refresh bounded sports and school demand events through fixed provider and PostgreSQL owners.

use super::{
    fixture_https::{Authority, HttpsClient},
    postgres::{Pool, ReadinessDatabase},
};
use ferry_application::pacific_projection;
use futures_util::future::join;
use hyper::Uri;
use rustls::RootCertStore;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::Instant;

const REQUEST_BUDGET: Duration = Duration::from_secs(10);
const JSON_LIMIT: usize = 4 * 1024 * 1024;
const HTML_LIMIT: usize = 2 * 1024 * 1024;
const SPORTS_PRESSURE: f64 = 0.1;
const SCHOOL_PRESSURE: f64 = 0.08;
const MARINERS: i64 = 136;

const SELECT: &str =
    concat!("SELECT \"id\" FROM \"DemandEvents\" WHERE \"source\"=$1 AND \"sourceId\"=$2 LIMIT 1",);
const INSERT: &str = concat!(
    "INSERT INTO \"DemandEvents\" (\"endsAt\",\"eventType\",\"location\",\"pressure\",",
    "\"source\",\"sourceId\",\"startsAt\",\"title\",\"createdAt\",\"updatedAt\") ",
    "VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$9)",
);
const UPDATE: &str = concat!(
    "UPDATE \"DemandEvents\" SET \"endsAt\"=$1,\"eventType\"=$2,\"location\"=$3,",
    "\"pressure\"=$4,\"source\"=$5,\"sourceId\"=$6,\"startsAt\"=$7,\"title\"=$8,",
    "\"updatedAt\"=$9 WHERE \"id\"=$10",
);
const CLEAN_SCHOOL: &str = concat!(
    "DELETE FROM \"DemandEvents\" WHERE \"eventType\"='school-break' ",
    "AND \"source\" IN ('generated-school-breaks','ospi-school-breaks') ",
    "AND \"startsAt\">=$1 AND \"startsAt\"<$2",
);

#[derive(Clone)]
pub(super) struct Runtime {
    pool: Arc<Pool>,
    mlb: HttpsClient,
    espn: HttpsClient,
    ospi: HttpsClient,
}

#[derive(Clone)]
struct Event {
    ends_at: i32,
    event_type: &'static str,
    location: &'static str,
    pressure: f64,
    source: &'static str,
    source_id: String,
    starts_at: i32,
    title: String,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum BreakKind {
    Winter,
    MidWinter,
    Spring,
}

#[derive(Clone)]
struct BreakRange {
    end: Date,
    kind: BreakKind,
    source: &'static str,
    start: Date,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Date {
    year: i32,
    month: u32,
    day: u32,
}

#[derive(Deserialize)]
struct MlbSchedule {
    #[serde(default)]
    dates: Vec<MlbDate>,
}

#[derive(Deserialize)]
struct MlbDate {
    #[serde(default)]
    games: Vec<MlbGame>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MlbGame {
    game_pk: i64,
    game_date: String,
    teams: MlbTeams,
}

#[derive(Deserialize)]
struct MlbTeams {
    away: MlbSide,
    home: MlbSide,
}

#[derive(Deserialize)]
struct MlbSide {
    team: MlbTeam,
}

#[derive(Deserialize)]
struct MlbTeam {
    #[serde(default)]
    id: i64,
    name: String,
}

#[derive(Deserialize)]
struct EspnSchedule {
    #[serde(default)]
    events: Vec<EspnEvent>,
}

#[derive(Deserialize)]
struct EspnEvent {
    #[serde(default)]
    competitions: Vec<EspnCompetition>,
    date: Option<String>,
    id: Option<String>,
    name: Option<String>,
}

#[derive(Deserialize)]
struct EspnCompetition {
    #[serde(default)]
    competitors: Vec<EspnCompetitor>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EspnCompetitor {
    home_away: Option<String>,
}

struct EspnTeam {
    league: &'static str,
    name: &'static str,
    slug: &'static str,
    team: &'static str,
}

const ESPN_TEAMS: [EspnTeam; 4] = [
    EspnTeam {
        league: "nfl",
        name: "Seattle Seahawks",
        slug: "football/nfl",
        team: "sea",
    },
    EspnTeam {
        league: "nhl",
        name: "Seattle Kraken",
        slug: "hockey/nhl",
        team: "sea",
    },
    EspnTeam {
        league: "mls",
        name: "Seattle Sounders",
        slug: "soccer/usa.1",
        team: "9726",
    },
    EspnTeam {
        league: "wnba",
        name: "Seattle Storm",
        slug: "basketball/wnba",
        team: "sea",
    },
];

impl Runtime {
    /// Bind public provider traffic to three fixed TLS identities and one private SQL pool.
    pub(super) fn production(
        database: &ReadinessDatabase,
        roots: RootCertStore,
    ) -> io::Result<Arc<Self>> {
        let mlb = HttpsClient::production_demand(roots.clone(), Authority::MlbStats)
            .map_err(|_| failure("MLB TLS configuration"))?;
        let espn = HttpsClient::production_demand(roots.clone(), Authority::EspnSite)
            .map_err(|_| failure("ESPN TLS configuration"))?;
        let ospi = HttpsClient::production_demand(roots, Authority::Ospi)
            .map_err(|_| failure("OSPI TLS configuration"))?;
        Ok(Arc::new(Self {
            pool: Arc::new(database.pool(1)),
            mlb,
            espn,
            ospi,
        }))
    }

    /// Bind all three fixed TLS identities to one loopback fixture transport.
    async fn fixture(
        database: &ReadinessDatabase,
        endpoint: SocketAddr,
        roots: RootCertStore,
    ) -> io::Result<Arc<Self>> {
        database.verify_fixture().await?;
        let mlb = HttpsClient::new(endpoint, roots.clone(), Authority::MlbStats)
            .map_err(|_| failure("MLB fixture configuration"))?;
        let espn = HttpsClient::new(endpoint, roots.clone(), Authority::EspnSite)
            .map_err(|_| failure("ESPN fixture configuration"))?;
        let ospi = HttpsClient::new(endpoint, roots, Authority::Ospi)
            .map_err(|_| failure("OSPI fixture configuration"))?;
        Ok(Arc::new(Self {
            pool: Arc::new(database.pool(1)),
            mlb,
            espn,
            ospi,
        }))
    }

    /// Run both source branches before reporting the shared refresh complete.
    pub(super) async fn run(&self, fence: Arc<AtomicBool>) -> io::Result<()> {
        still_owned(&fence)?;
        let today = pacific_today()?;
        let (sports, school) = join(
            self.run_sports(today, Arc::clone(&fence)),
            self.run_school(today, Arc::clone(&fence)),
        )
        .await;
        sports?;
        school
    }

    /// Retain the installed MLB-then-ESPN collection followed by one serial write batch.
    async fn run_sports(&self, today: Date, fence: Arc<AtomicBool>) -> io::Result<()> {
        let sports_start = add_months(today, -1)?;
        let sports_end = add_years(today, 1)?;
        let mut sports = self.fetch_mlb(sports_start, sports_end, &fence).await?;
        sports.extend(self.fetch_espn(sports_start, sports_end, &fence).await);
        self.persist(&sports, &fence).await
    }

    /// Retain OSPI cleanup and fallback writes independently of the sibling sports outcome.
    async fn run_school(&self, today: Date, fence: Arc<AtomicBool>) -> io::Result<()> {
        let (school, official_years) = self.fetch_school(today, &fence).await?;
        // remove generated fallbacks only for years with accepted official replacements
        for year in official_years {
            still_owned(&fence)?;
            self.clean_school_year(year, &fence).await?;
        }
        self.persist(&school, &fence).await
    }

    /// Close the private pool after the scheduler drains all admitted refreshes.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }

    /// Fetch the Mariners schedule and retain only Seattle home games.
    async fn fetch_mlb(&self, from: Date, to: Date, fence: &AtomicBool) -> io::Result<Vec<Event>> {
        let target: Uri = format!(
            "/api/v1/schedule?endDate={}&sportId=1&startDate={}&teamId={MARINERS}",
            format_date(to),
            format_date(from),
        )
        .parse()
        .map_err(|_| failure("MLB request"))?;
        let schedule: MlbSchedule = self.get_json(&self.mlb, target, fence).await?;
        let mut events = Vec::new();
        // preserve provider date and game order before the serial SQL writer
        for date in schedule.dates {
            for game in date.games {
                // the source stores only Mariners home games
                if game.teams.home.team.id != MARINERS {
                    continue;
                }
                let starts =
                    parse_rfc3339_seconds(&game.game_date).ok_or(failure("MLB event date"))?;
                events.push(sports_event(
                    starts,
                    "mlb-stats-api",
                    format!("mlb-{}", game.game_pk),
                    format!("{} at Seattle Mariners", game.teams.away.team.name),
                )?);
            }
        }
        Ok(events)
    }

    /// Fetch each installed ESPN team/year and isolate a rejected team like Promise.all catches.
    async fn fetch_espn(&self, from: Date, to: Date, fence: &AtomicBool) -> Vec<Event> {
        let mut years = BTreeSet::new();
        years.insert(from.year);
        years.insert(to.year);
        let from_seconds = pacific_midnight(from).unwrap_or(i64::MIN);
        let to_seconds = pacific_midnight(to).unwrap_or(i64::MAX);
        let mut events = Vec::new();
        // source order is team-major and then ascending distinct year
        for team in ESPN_TEAMS {
            for year in &years {
                // a revoked owner stops all successor provider calls
                if still_owned(fence).is_err() {
                    return events;
                }
                let target: Uri = match format!(
                    "/apis/site/v2/sports/{}/teams/{}/schedule?dates={year}",
                    team.slug, team.team,
                )
                .parse()
                {
                    Ok(target) => target,
                    Err(_) => continue,
                };
                let Ok(schedule) = self
                    .get_json::<EspnSchedule>(&self.espn, target, fence)
                    .await
                else {
                    eprintln!("demand events skipped {} schedule", team.name);
                    continue;
                };
                // retain only complete, in-window home-game records
                for event in schedule.events {
                    let home = event.competitions.iter().any(|competition| {
                        competition
                            .competitors
                            .iter()
                            .any(|competitor| competitor.home_away.as_deref() == Some("home"))
                    });
                    let (Some(id), Some(date)) = (event.id, event.date) else {
                        continue;
                    };
                    let Some(starts) = parse_rfc3339_seconds(&date) else {
                        continue;
                    };
                    // the installed DateTime comparison includes both endpoints
                    if !home || starts < from_seconds || starts > to_seconds {
                        continue;
                    }
                    let title = event
                        .name
                        .unwrap_or_else(|| format!("{} home game", team.name));
                    if let Ok(projected) = sports_event(
                        starts,
                        "espn-site-api",
                        format!("{}-{id}", team.league),
                        title,
                    ) {
                        events.push(projected);
                    }
                }
            }
        }
        events
    }

    /// Fetch official OSPI pages and retain reviewed generated ranges when a page is unavailable.
    async fn fetch_school(
        &self,
        today: Date,
        fence: &AtomicBool,
    ) -> io::Result<(Vec<Event>, BTreeSet<i32>)> {
        let from = add_years(today, -1)?;
        let to = add_years(today, 2)?;
        let first = from.year.checked_sub(1).ok_or(failure("school years"))?;
        let mut ranges = Vec::new();
        let mut official_years = BTreeSet::new();
        // scan the same inclusive school-year starts as the source year cursor
        for year in first..=to.year {
            still_owned(fence)?;
            let target: Uri = format!(
                "/about-ospi/about-school-districts/{}-{:02}-school-breaks",
                year,
                (year + 1).rem_euclid(100),
            )
            .parse()
            .map_err(|_| failure("OSPI request"))?;
            let deadline = Instant::now() + REQUEST_BUDGET;
            let response = self
                .ospi
                .get(target, "text/html", deadline)
                .await
                .map_err(|_| failure("OSPI request"))?;
            let official = if response.status().is_success() {
                let body = response
                    .body(HTML_LIMIT, deadline)
                    .await
                    .map_err(|_| failure("OSPI response"))?;
                parse_ospi_ranges(&String::from_utf8_lossy(&body), year)
            } else {
                eprintln!("demand events OSPI school breaks unavailable year={year}");
                Vec::new()
            };
            // one nonempty official page replaces generated rows for that school year
            if official.is_empty() {
                ranges.extend(generated_ranges(year)?);
            } else {
                official_years.insert(year);
                ranges.extend(official);
            }
        }
        let from_seconds = pacific_midnight(from)?;
        let to_seconds = pacific_midnight(to)?;
        let mut events = Vec::new();
        // preserve ranges whose inclusive day window overlaps the requested interval
        for range in ranges {
            let starts = pacific_midnight(range.start)?;
            let ends = pacific_midnight(add_days(range.end, 1)?)?
                .checked_sub(1)
                .ok_or(failure("school event range"))?;
            if ends < from_seconds || starts > to_seconds {
                continue;
            }
            events.push(school_event(range, starts, ends)?);
        }
        Ok((events, official_years))
    }

    /// Decode one bounded JSON provider response without redirect or retry.
    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        client: &HttpsClient,
        target: Uri,
        fence: &AtomicBool,
    ) -> io::Result<T> {
        still_owned(fence)?;
        let deadline = Instant::now() + REQUEST_BUDGET;
        let response = client
            .get(target, "application/json", deadline)
            .await
            .map_err(|_| failure("demand provider request"))?;
        // unsuccessful sports responses reject their local provider branch
        if !response.status().is_success() {
            return Err(failure("demand provider status"));
        }
        let body = response
            .body(JSON_LIMIT, deadline)
            .await
            .map_err(|_| failure("demand provider response"))?;
        serde_json::from_slice(&body).map_err(|_| failure("demand provider JSON"))
    }

    /// Persist one ordered event batch through select then create/update statements.
    async fn persist(&self, events: &[Event], fence: &AtomicBool) -> io::Result<()> {
        // preserve source order and expose no concurrent unique-key race
        for event in events {
            still_owned(fence)?;
            let deadline = Instant::now() + REQUEST_BUDGET;
            let lease = self
                .pool
                .checkout()
                .await
                .ok_or(failure("demand database checkout"))?;
            let selected = lease
                .bounded(
                    deadline,
                    lease
                        .client()
                        .query_opt(SELECT, &[&event.source, &event.source_id]),
                )
                .await
                .map_err(|_| failure("demand event select"))?;
            still_owned(fence)?;
            let now = SystemTime::now();
            let common: [&(dyn tokio_postgres::types::ToSql + Sync); 9] = [
                &event.ends_at,
                &event.event_type,
                &event.location,
                &event.pressure,
                &event.source,
                &event.source_id,
                &event.starts_at,
                &event.title,
                &now,
            ];
            let written = if let Some(row) = selected {
                let id: i32 = row.try_get(0).map_err(|_| failure("demand event row"))?;
                let mut update = common.to_vec();
                update.push(&id);
                lease
                    .bounded(deadline, lease.client().execute(UPDATE, &update))
                    .await
            } else {
                lease
                    .bounded(deadline, lease.client().execute(INSERT, &common))
                    .await
            }
            .map_err(|_| failure("demand event write"))?;
            // each source event must address exactly one durable row
            if written != 1 {
                return Err(failure("demand event write receipt"));
            }
            self.pool.release(lease);
        }
        Ok(())
    }

    /// Delete stale generated and official school rows only for one replaced school year.
    async fn clean_school_year(&self, year: i32, fence: &AtomicBool) -> io::Result<()> {
        let start = pacific_midnight(Date {
            year,
            month: 8,
            day: 1,
        })?;
        let end = pacific_midnight(Date {
            year: year.checked_add(1).ok_or(failure("school cleanup"))?,
            month: 8,
            day: 1,
        })?;
        let start = i32::try_from(start).map_err(|_| failure("school cleanup"))?;
        let end = i32::try_from(end).map_err(|_| failure("school cleanup"))?;
        still_owned(fence)?;
        let deadline = Instant::now() + REQUEST_BUDGET;
        let lease = self
            .pool
            .checkout()
            .await
            .ok_or(failure("demand database checkout"))?;
        lease
            .bounded(
                deadline,
                lease.client().execute(CLEAN_SCHOOL, &[&start, &end]),
            )
            .await
            .map_err(|_| failure("school cleanup"))?;
        self.pool.release(lease);
        Ok(())
    }
}

/// Exercise both provider branches and physical writes only against marked fixtures.
pub(super) async fn verify_disposable(
    database: &ReadinessDatabase,
    endpoint: SocketAddr,
    roots: RootCertStore,
) -> io::Result<()> {
    let runtime = Runtime::fixture(database, endpoint, roots).await?;
    let rejected = runtime.run(Arc::new(AtomicBool::new(false))).await;
    let accepted = runtime.run(Arc::new(AtomicBool::new(true))).await;
    runtime.close().await;
    // a closed fence proves no provider or database successor was admitted
    if rejected.is_ok() || accepted.is_err() {
        return Err(failure("demand fixture outcome"));
    }
    Ok(())
}

/// Project one sports event with the installed four-hour pressure window.
fn sports_event(
    starts: i64,
    source: &'static str,
    source_id: String,
    title: String,
) -> io::Result<Event> {
    Ok(Event {
        ends_at: i32::try_from(
            starts
                .checked_add(4 * 3_600)
                .ok_or(failure("sports range"))?,
        )
        .map_err(|_| failure("sports range"))?,
        event_type: "sports",
        location: "seattle-stadium",
        pressure: SPORTS_PRESSURE,
        source,
        source_id,
        starts_at: i32::try_from(starts).map_err(|_| failure("sports range"))?,
        title,
    })
}

/// Project one school range with its stable identity and pressure.
fn school_event(range: BreakRange, starts: i64, ends: i64) -> io::Result<Event> {
    let kind = match range.kind {
        BreakKind::Winter => "winter",
        BreakKind::MidWinter => "mid-winter",
        BreakKind::Spring => "spring",
    };
    let start = format_date(range.start);
    let end = format_date(range.end);
    Ok(Event {
        ends_at: i32::try_from(ends).map_err(|_| failure("school range"))?,
        event_type: "school-break",
        location: "washington-state",
        pressure: SCHOOL_PRESSURE,
        source: range.source,
        source_id: format!("{}-{kind}-{start}-{end}", range.source),
        starts_at: i32::try_from(starts).map_err(|_| failure("school range"))?,
        title: format!("Washington {kind} school break"),
    })
}

/// Select the most common valid OSPI range for each supported break kind.
fn parse_ospi_ranges(html: &str, year: i32) -> Vec<BreakRange> {
    let text = strip_html(html);
    let pairs = date_pairs(&text, year);
    let mut counts: BTreeMap<(BreakKind, Date, Date), usize> = BTreeMap::new();
    // reject reversed and unsupported date pairs before majority counting
    for (start, end) in pairs {
        let Some(kind) = break_kind(start, end) else {
            continue;
        };
        *counts.entry((kind, start, end)).or_default() += 1;
    }
    let mut best: BTreeMap<BreakKind, (usize, Date, Date)> = BTreeMap::new();
    // retain the first range when counts tie like the source's strict greater-than comparison
    for ((kind, start, end), count) in counts {
        if best.get(&kind).is_none_or(|current| count > current.0) {
            best.insert(kind, (count, start, end));
        }
    }
    let mut ranges: Vec<_> = best
        .into_iter()
        .map(|(kind, (_, start, end))| BreakRange {
            end,
            kind,
            source: "ospi-school-breaks",
            start,
        })
        .collect();
    ranges.sort_by_key(|range| days_from_civil(range.start));
    ranges
}

/// Remove markup while retaining digit, slash and hyphen boundaries for range recognition.
fn strip_html(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut tag = false;
    // tags become spaces so adjacent table cells cannot merge date tokens
    for character in html.chars() {
        if character == '<' {
            tag = true;
            text.push(' ');
        } else if character == '>' {
            tag = false;
            text.push(' ');
        } else if !tag {
            text.push(character);
        }
    }
    text
}

/// Scan bounded date-range tokens without admitting general regular-expression behavior.
fn date_pairs(text: &str, school_year: i32) -> Vec<(Date, Date)> {
    let bytes = text.as_bytes();
    let mut pairs = Vec::new();
    let mut cursor = 0;
    // advance after each attempted first date to guarantee linear progress
    while cursor < bytes.len() {
        let Some((start, after_start)) = parse_school_date(bytes, cursor, school_year) else {
            cursor += 1;
            continue;
        };
        let mut separator = after_start;
        while bytes.get(separator).is_some_and(u8::is_ascii_whitespace) {
            separator += 1;
        }
        if bytes.get(separator) != Some(&b'-') {
            cursor = after_start;
            continue;
        }
        separator += 1;
        while bytes.get(separator).is_some_and(u8::is_ascii_whitespace) {
            separator += 1;
        }
        if let Some((end, after_end)) = parse_school_date(bytes, separator, school_year)
            && days_from_civil(end) >= days_from_civil(start)
        {
            pairs.push((start, end));
            cursor = after_end;
        } else {
            cursor = after_start;
        }
    }
    pairs
}

/// Parse M/D, M/D/YY or M/D/YYYY at one exact byte position.
fn parse_school_date(bytes: &[u8], start: usize, school_year: i32) -> Option<(Date, usize)> {
    let (month, cursor) = digits(bytes, start, 2)?;
    if bytes.get(cursor) != Some(&b'/') {
        return None;
    }
    let (day, mut cursor) = digits(bytes, cursor + 1, 2)?;
    let mut year = if month >= 8 {
        school_year
    } else {
        school_year.checked_add(1)?
    };
    if bytes.get(cursor) == Some(&b'/') {
        let (parsed, end) = digits(bytes, cursor + 1, 4)?;
        // reject a one-digit explicit year while retaining source two-digit normalization
        if end - cursor - 1 < 2 {
            return None;
        }
        year = if parsed < 100 {
            i32::try_from(parsed).ok()?.checked_add(2_000)?
        } else {
            i32::try_from(parsed).ok()?
        };
        cursor = end;
    }
    let date = Date { year, month, day };
    valid_date(date).then_some((date, cursor))
}

/// Read one or two/four decimal digits without overflow.
fn digits(bytes: &[u8], start: usize, max: usize) -> Option<(u32, usize)> {
    let mut cursor = start;
    let mut value = 0_u32;
    // stop at the caller's token-width boundary
    while cursor < bytes.len() && cursor - start < max && bytes[cursor].is_ascii_digit() {
        value = value
            .checked_mul(10)?
            .checked_add(u32::from(bytes[cursor] - b'0'))?;
        cursor += 1;
    }
    (cursor > start).then_some((value, cursor))
}

/// Classify only the three installed break shapes.
fn break_kind(start: Date, end: Date) -> Option<BreakKind> {
    let duration = days_from_civil(end) - days_from_civil(start) + 1;
    if start.month == 12 || end.month == 1 {
        Some(BreakKind::Winter)
    } else if start.month == 2 && duration <= 7 {
        Some(BreakKind::MidWinter)
    } else if matches!(start.month, 3 | 4) && duration <= 14 {
        Some(BreakKind::Spring)
    } else {
        None
    }
}

/// Generate the exact three reviewed fallbacks for one school year.
fn generated_ranges(year: i32) -> io::Result<[BreakRange; 3]> {
    let winter = Date {
        year,
        month: 12,
        day: 22,
    };
    let presidents = third_monday(year.checked_add(1).ok_or(failure("school range"))?, 2)?;
    let spring = Date {
        year: year.checked_add(1).ok_or(failure("school range"))?,
        month: 4,
        day: 6,
    };
    Ok([
        BreakRange {
            end: add_days(winter, 11)?,
            kind: BreakKind::Winter,
            source: "generated-school-breaks",
            start: winter,
        },
        BreakRange {
            end: add_days(presidents, 4)?,
            kind: BreakKind::MidWinter,
            source: "generated-school-breaks",
            start: presidents,
        },
        BreakRange {
            end: add_days(spring, 4)?,
            kind: BreakKind::Spring,
            source: "generated-school-breaks",
            start: spring,
        },
    ])
}

/// Resolve the third Monday in one Gregorian month.
fn third_monday(year: i32, month: u32) -> io::Result<Date> {
    let first = Date {
        year,
        month,
        day: 1,
    };
    let weekday = (days_from_civil(first) + 3).rem_euclid(7) + 1;
    let until_monday = (8 - weekday).rem_euclid(7);
    add_days(first, until_monday + 14)
}

/// Parse an RFC3339 provider instant with seconds, optional fraction and fixed offset.
fn parse_rfc3339_seconds(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.len() < 20
        || bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || bytes.get(10) != Some(&b'T')
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return None;
    }
    let number = |start: usize, end: usize| value.get(start..end)?.parse::<u32>().ok();
    let date = Date {
        year: i32::try_from(number(0, 4)?).ok()?,
        month: number(5, 7)?,
        day: number(8, 10)?,
    };
    let hour = number(11, 13)?;
    let minute = number(14, 16)?;
    let second = number(17, 19)?;
    if !valid_date(date) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut cursor = 19;
    // fractions affect only subsecond precision and the stored INTEGER truncates them
    if bytes.get(cursor) == Some(&b'.') {
        cursor += 1;
        let fraction_start = cursor;
        while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
            cursor += 1;
        }
        if cursor == fraction_start {
            return None;
        }
    }
    let offset = match bytes.get(cursor) {
        Some(b'Z') if cursor + 1 == bytes.len() => 0_i64,
        Some(sign @ (b'+' | b'-')) if cursor + 6 == bytes.len() => {
            let hours = value.get(cursor + 1..cursor + 3)?.parse::<i64>().ok()?;
            let minutes = value.get(cursor + 4..cursor + 6)?.parse::<i64>().ok()?;
            if bytes.get(cursor + 3) != Some(&b':') || hours > 23 || minutes > 59 {
                return None;
            }
            let seconds = hours * 3_600 + minutes * 60;
            if *sign == b'+' { seconds } else { -seconds }
        }
        _ => return None,
    };
    days_from_civil(date)
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second))?
        .checked_sub(offset)
}

/// Resolve the current reviewed Pacific civil date.
fn pacific_today() -> io::Result<Date> {
    let seconds = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| failure("system clock"))?
            .as_secs(),
    )
    .map_err(|_| failure("system clock"))?;
    let local = seconds
        .checked_add(i64::from(pacific_projection::offset_at_utc(seconds)))
        .ok_or(failure("Pacific date"))?;
    Ok(civil_from_days(local.div_euclid(86_400)))
}

/// Resolve one ordinary Pacific local midnight through reviewed DST offsets.
fn pacific_midnight(date: Date) -> io::Result<i64> {
    let local = days_from_civil(date)
        .checked_mul(86_400)
        .ok_or(failure("Pacific date"))?;
    let guess = local
        .checked_add(8 * 3_600)
        .ok_or(failure("Pacific date"))?;
    local
        .checked_sub(i64::from(pacific_projection::offset_at_utc(guess)))
        .ok_or(failure("Pacific date"))
}

/// Add whole days without normalization ambiguity.
fn add_days(date: Date, days: i64) -> io::Result<Date> {
    Ok(civil_from_days(
        days_from_civil(date)
            .checked_add(days)
            .ok_or(failure("calendar range"))?,
    ))
}

/// Add whole years and clamp February 29 like Luxon.
fn add_years(date: Date, years: i32) -> io::Result<Date> {
    let year = date
        .year
        .checked_add(years)
        .ok_or(failure("calendar range"))?;
    let day = date.day.min(days_in_month(year, date.month));
    Ok(Date {
        year,
        month: date.month,
        day,
    })
}

/// Add whole months and clamp the target month like Luxon.
fn add_months(date: Date, months: i32) -> io::Result<Date> {
    let total = date
        .year
        .checked_mul(12)
        .and_then(|value| value.checked_add(i32::try_from(date.month).ok()? - 1))
        .and_then(|value| value.checked_add(months))
        .ok_or(failure("calendar range"))?;
    let year = total.div_euclid(12);
    let month = u32::try_from(total.rem_euclid(12) + 1).map_err(|_| failure("calendar range"))?;
    Ok(Date {
        year,
        month,
        day: date.day.min(days_in_month(year, month)),
    })
}

/// Convert a Gregorian date to Unix epoch days.
fn days_from_civil(date: Date) -> i64 {
    let year = i64::from(date.year) - i64::from(date.month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = i64::from(date.month) + if date.month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month + 2) / 5 + i64::from(date.day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Convert Unix epoch days to one Gregorian date.
fn civil_from_days(days: i64) -> Date {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    Date {
        year: i32::try_from(year).unwrap_or(0),
        month: u32::try_from(month).unwrap_or(0),
        day: u32::try_from(day).unwrap_or(0),
    }
}

/// Reject normalized or out-of-range civil dates.
fn valid_date(date: Date) -> bool {
    (1..=12).contains(&date.month) && (1..=days_in_month(date.year, date.month)).contains(&date.day)
}

/// Return the exact Gregorian month length.
fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.rem_euclid(4) == 0
            && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0) =>
        {
            29
        }
        2 => 28,
        _ => 0,
    }
}

/// Format one provider calendar date.
fn format_date(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

/// Stop every successor effect as soon as scheduler ownership is revoked.
fn still_owned(fence: &AtomicBool) -> io::Result<()> {
    fence
        .load(Ordering::Acquire)
        .then_some(())
        .ok_or(failure("demand event owner revoked"))
}

/// Keep provider and database diagnostics value-free at the scheduler boundary.
fn failure(message: &'static str) -> io::Error {
    io::Error::other(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Preserve provider instant parsing across fractions and fixed offsets.
    #[test]
    fn parses_provider_instants() {
        assert_eq!(
            parse_rfc3339_seconds("2026-06-01T20:00:00Z"),
            Some(1_780_344_000),
        );
        assert_eq!(
            parse_rfc3339_seconds("2026-06-01T13:00:00.999-07:00"),
            Some(1_780_344_000),
        );
        assert_eq!(parse_rfc3339_seconds("2026-02-31T00:00:00Z"), None);
    }

    /// Select the majority official range and keep generated calendar math stable.
    #[test]
    fn parses_official_and_generated_breaks() {
        let html = "<p>12/22 - 1/2</p><p>12/22 - 1/2</p><p>12/23 - 1/3</p>\
                    <td>2/16-2/20</td><td>4/6 - 4/10</td>";
        let parsed = parse_ospi_ranges(html, 2026);
        assert_eq!(parsed.len(), 3);
        assert_eq!(
            parsed[0].start,
            Date {
                year: 2026,
                month: 12,
                day: 22
            }
        );
        let generated = generated_ranges(2026).expect("generated ranges");
        assert_eq!(
            generated[1].start,
            Date {
                year: 2027,
                month: 2,
                day: 15
            }
        );
    }
}
