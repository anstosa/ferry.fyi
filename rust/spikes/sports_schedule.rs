//! Coordinate the sports job's requests, rows and persistence without provider or database I/O.

use std::collections::VecDeque;
use std::fmt;

use demand_event_persist::{Event, EventType, Title};

pub const MARINERS_ID: i32 = 136;
const ACCEPT: &str = "application/json";
const LOCATION: &str = "seattle-stadium";
const PRESSURE: f64 = 0.1;
const DATE_LIMIT_MS: u64 = 8_640_000_000_000_000;
const GAME_MS: i64 = 4 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Team {
    Nfl,
    Nhl,
    Mls,
    Wnba,
}

impl Team {
    const ORDERED: [Self; 4] = [Self::Nfl, Self::Nhl, Self::Mls, Self::Wnba];

    // preserve the source key prefix and endpoint slug
    const fn descriptor(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Nfl => ("nfl", "football/nfl", "sea", "Seattle Seahawks"),
            Self::Nhl => ("nhl", "hockey/nhl", "sea", "Seattle Kraken"),
            Self::Mls => ("mls", "soccer/usa.1", "9726", "Seattle Sounders"),
            Self::Wnba => ("wnba", "basketball/wnba", "sea", "Seattle Storm"),
        }
    }

    // keep warning, url and row identities consistent
    pub const fn code(self) -> &'static str {
        self.descriptor().0
    }

    // select the original result position independently of completion order
    const fn index(self) -> usize {
        match self {
            Self::Nfl => 0,
            Self::Nhl => 1,
            Self::Mls => 2,
            Self::Wnba => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Mlb,
    Espn { team: Team, year: i32 },
}

impl fmt::Display for Key {
    // name one request and its specific season for replay
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mlb => f.write_str("mlb"),
            Self::Espn { team, year } => write!(f, "{}:{year}", team.code()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Mlb,
    Persist,
}

impl Phase {
    // expose the two terminal external failure phases
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mlb => "mlb",
            Self::Persist => "persist",
        }
    }
}

// use already resolved endpoints in their original wall zones
#[derive(Clone, Copy)]
pub struct Window<'a> {
    pub from_date: &'a str,
    pub to_date: &'a str,
    pub from_year: i32,
    pub to_year: i32,
    pub from_ms: i64,
    pub to_ms: i64,
}

impl Window<'_> {
    // match inclusive comparisons, including the invalid datetime case
    pub fn includes(&self, start: Start) -> bool {
        match start {
            Start::Millis(ms) => ms >= self.from_ms && ms <= self.to_ms,
            Start::Invalid => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Start {
    Millis(i64),
    Invalid,
}

impl Start {
    // match elapsed hours and millisecond precision at the output boundary
    fn bounds(self) -> (f64, f64) {
        match self {
            Self::Millis(ms) => {
                let end = ms
                    .checked_add(GAME_MS)
                    .filter(|value| value.unsigned_abs() <= DATE_LIMIT_MS);
                (seconds(ms), end.map_or(f64::NAN, seconds))
            }
            Self::Invalid => (f64::NAN, f64::NAN),
        }
    }
}

// preserve a fractional second when the provider supplies milliseconds
fn seconds(ms: i64) -> f64 {
    ms as f64 / 1_000.0
}

pub struct MlbGame {
    pub home_id: i32,
    // carry the exact interpolation of the provider's key
    pub game_pk: String,
    pub start: Start,
    pub away_name: String,
}

pub struct EspnGame {
    // presence means the raw provider value was truthy before interpolation
    pub id: Option<String>,
    pub start: Option<Start>,
    pub home: bool,
    pub name: Option<OwnedTitle>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum OwnedTitle {
    Text(String),
    Number(String),
    Bool(bool),
    Array,
    Object,
}

impl OwnedTitle {
    // lend the provider value without converting its javascript kind
    fn title(&self) -> Title<'_> {
        match self {
            Self::Text(value) => Title::Text(value),
            Self::Number(value) => Title::Number(value),
            Self::Bool(value) => Title::Bool(*value),
            Self::Array => Title::Array,
            Self::Object => Title::Object,
        }
    }
}

pub enum Reply {
    Mlb(Vec<MlbGame>),
    Espn {
        games: Vec<EspnGame>,
        // the original forEach keeps rows produced before a shape error
        partial_failure: Option<String>,
    },
    Failed(String),
}

#[derive(Debug)]
pub struct Row {
    source: &'static str,
    source_id: String,
    start: Start,
    title: OwnedTitle,
}

impl Row {
    // borrow the fields expected by the verified demand-event writer
    pub fn event(&self) -> Event<'_> {
        let (starts_at, ends_at) = self.start.bounds();
        Event {
            ends_at,
            event_type: EventType::Sports,
            location: LOCATION,
            pressure: PRESSURE,
            source: self.source,
            source_id: &self.source_id,
            starts_at,
            title: self.title.title(),
        }
    }
}

#[derive(Debug)]
pub enum Action<'a> {
    Request {
        key: Key,
        url: String,
        accept: &'static str,
    },
    Warn {
        team: Team,
        message: String,
    },
    Persist(&'a [Row]),
    Pending,
    Done {
        events_written: usize,
    },
    Failed {
        phase: Phase,
        cause: &'a str,
    },
    Limit,
}

#[derive(Debug, Eq, PartialEq)]
pub struct ProtocolError;

enum Scheduled {
    Fetch(Key),
    Warn(Team, String),
}

enum Stage {
    Mlb,
    Espn([Option<i32>; 4]),
    PersistReady,
    Persisting,
    Done,
    Failed(Phase, String),
    Limit,
}

// own pending transport keys and provider-order rows, not transport handles
pub struct Job<'a> {
    window: Window<'a>,
    max_events: usize,
    event_count: usize,
    queue: VecDeque<Scheduled>,
    rows: Vec<Row>,
    groups: [Vec<Row>; 4],
    stage: Stage,
}

// encode a single query value according to URLSearchParams
fn encoded(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut output = String::with_capacity(input.len());
    // encode utf8 bytes without changing ordinary iso dates
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                output.push(char::from(byte));
            }
            b' ' => output.push('+'),
            _ => {
                output.push('%');
                output.push(char::from(HEX[usize::from(byte >> 4)]));
                output.push(char::from(HEX[usize::from(byte & 15)]));
            }
        }
    }
    output
}

impl<'a> Job<'a> {
    // enqueue only mlb until its result is acknowledged
    pub fn new(window: Window<'a>, max_events: usize) -> Self {
        Self {
            window,
            max_events,
            event_count: 0,
            queue: VecDeque::from([Scheduled::Fetch(Key::Mlb)]),
            rows: Vec::new(),
            groups: std::array::from_fn(|_| Vec::new()),
            stage: Stage::Mlb,
        }
    }

    // build the original url and query order for each surfaced request
    fn url(&self, key: Key) -> String {
        match key {
            Key::Mlb => format!(
                "https://statsapi.mlb.com/api/v1/schedule?endDate={}&sportId=1&startDate={}&teamId={MARINERS_ID}",
                encoded(self.window.to_date),
                encoded(self.window.from_date)
            ),
            Key::Espn { team, year } => {
                let (_, slug, identifier, _) = team.descriptor();
                format!(
                    "https://site.api.espn.com/apis/site/v2/sports/{slug}/teams/{identifier}/schedule?dates={year}"
                )
            }
        }
    }

    // emit one queued effect; drain the effects before accepting the next completion
    pub fn poll(&mut self) -> Action<'_> {
        // release startup and followup effects before reading any terminal state
        if let Some(scheduled) = self.queue.pop_front() {
            return match scheduled {
                Scheduled::Fetch(key) => Action::Request {
                    key,
                    url: self.url(key),
                    accept: ACCEPT,
                },
                Scheduled::Warn(team, cause) => Action::Warn {
                    team,
                    message: format!("Skipped {} schedule: {cause}", team.descriptor().3),
                },
            };
        }
        match self.stage {
            Stage::Mlb | Stage::Espn(_) | Stage::Persisting => Action::Pending,
            Stage::PersistReady => {
                self.stage = Stage::Persisting;
                Action::Persist(&self.rows)
            }
            Stage::Done => Action::Done {
                events_written: self.event_count,
            },
            Stage::Failed(phase, ref cause) => Action::Failed { phase, cause },
            Stage::Limit => Action::Limit,
        }
    }

    // keep output admission bounded without changing a provider failure into a warning
    fn push(&mut self, row: Row, team: Option<Team>) -> bool {
        let output = team.map_or(&mut self.rows, |team| &mut self.groups[team.index()]);
        // allocation limits stop this local candidate before any write
        if self.event_count == self.max_events || output.try_reserve(1).is_err() {
            self.stage = Stage::Limit;
            return false;
        }
        output.push(row);
        self.event_count += 1;
        true
    }

    // filter mariners home games without a second date filter
    fn mariners(&mut self, games: Vec<MlbGame>) {
        // retain the provider's nested date and game ordering from the decoder
        for game in games {
            // ignore away games before constructing a row
            if game.home_id != MARINERS_ID {
                continue;
            }
            let row = Row {
                source: "mlb-stats-api",
                source_id: format!("mlb-{}", game.game_pk),
                start: game.start,
                title: OwnedTitle::Text(format!("{} at Seattle Mariners", game.away_name)),
            };
            // stop admission before opening any espn request
            if !self.push(row, None) {
                return;
            }
        }
        let year = self.window.from_year;
        self.stage = Stage::Espn([Some(year); 4]);
        // launch the first request in every team lane before settling one
        for team in Team::ORDERED {
            self.queue
                .push_back(Scheduled::Fetch(Key::Espn { team, year }));
        }
    }

    // apply the ESPN row guards after normalizing the provider identity
    fn espn_row(&self, team: Team, game: EspnGame) -> Option<Row> {
        let id = game.id?;
        let start = game.start?;
        // leave invalid date objects on the row since both legacy comparisons are false
        if !game.home || !self.window.includes(start) {
            return None;
        }
        Some(Row {
            source: "espn-site-api",
            source_id: format!("{}-{id}", team.code()),
            start,
            title: game
                .name
                .unwrap_or_else(|| OwnedTitle::Text(format!("{} home game", team.descriptor().3))),
        })
    }

    // publish the completed groups in original team order
    fn prepare_persist(&mut self) {
        // reserve space once when joining the separate lane buffers
        if self
            .rows
            .try_reserve(self.event_count - self.rows.len())
            .is_err()
        {
            self.stage = Stage::Limit;
            return;
        }
        // preserve the promise-all output order independently of timing
        for group in &mut self.groups {
            self.rows.append(group);
        }
        self.stage = Stage::PersistReady;
    }

    // complete one espn year while leaving other lanes live
    fn finish_espn(
        &mut self,
        mut inflight: [Option<i32>; 4],
        team: Team,
        year: i32,
        games: Vec<EspnGame>,
        cause: Option<String>,
    ) {
        // retain the accepted prefix before a decoder reports an error
        for game in games {
            // leave filtered records out of the pending write
            if let Some(row) = self.espn_row(team, game)
                && !self.push(row, Some(team))
            {
                return;
            }
        }
        // log a per-year failure before the lane can start another request
        if let Some(cause) = cause {
            self.queue.push_back(Scheduled::Warn(team, cause));
        }
        let next_year = (self.window.from_year != self.window.to_year
            && year == self.window.from_year)
            .then_some(self.window.to_year);
        inflight[team.index()] = next_year;
        // advance only to the other endpoint year, not intervening years
        if let Some(year) = next_year {
            self.queue
                .push_back(Scheduled::Fetch(Key::Espn { team, year }));
        }
        // expose persistence only after every lane's last settlement
        if inflight.iter().all(Option::is_none) {
            self.prepare_persist();
        } else {
            self.stage = Stage::Espn(inflight);
        }
    }

    // accept only a fully dispatched request's own result
    pub fn settle(&mut self, key: Key, reply: Reply) -> Result<(), ProtocolError> {
        // keep one ordered effect drain between adapter settlements
        if !self.queue.is_empty() {
            return Err(ProtocolError);
        }
        match (&self.stage, key, reply) {
            (Stage::Mlb, Key::Mlb, Reply::Mlb(games)) => self.mariners(games),
            (Stage::Mlb, Key::Mlb, Reply::Failed(cause)) => {
                self.stage = Stage::Failed(Phase::Mlb, cause);
            }
            (
                Stage::Espn(inflight),
                Key::Espn { team, year },
                Reply::Espn {
                    games,
                    partial_failure,
                },
            ) if inflight[team.index()] == Some(year) => {
                self.finish_espn(*inflight, team, year, games, partial_failure);
            }
            (Stage::Espn(inflight), Key::Espn { team, year }, Reply::Failed(cause))
                if inflight[team.index()] == Some(year) =>
            {
                self.finish_espn(*inflight, team, year, Vec::new(), Some(cause));
            }
            _ => return Err(ProtocolError),
        }
        Ok(())
    }

    // finish only after the sole persistence effect returns
    pub fn persisted(&mut self, result: Result<(), String>) -> Result<(), ProtocolError> {
        // do not admit persistence acknowledgments before emitting the batch
        if !matches!(self.stage, Stage::Persisting) {
            return Err(ProtocolError);
        }
        self.stage = match result {
            Ok(()) => Stage::Done,
            Err(cause) => Stage::Failed(Phase::Persist, cause),
        };
        Ok(())
    }
}

#[cfg(test)]
#[path = "sports_schedule_tests.rs"]
mod tests;
