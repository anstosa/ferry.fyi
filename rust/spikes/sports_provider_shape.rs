//! Traverse decoded MLB and ESPN payloads in the source program's order.

pub use js_json_text::{Json, Kind};
use js_json_text::{Text, coerce};
use sports_provider_iso::{Lookup, decode};
use sports_schedule::{EspnGame, MARINERS_ID, MlbGame, OwnedTitle, Reply, Start, Window};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Clock(sports_provider_iso::Error),
    Coercion(js_json_text::Error),
    InvalidView,
    Limit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub records: usize,
    pub coercion: js_json_text::Limits,
}

#[derive(Clone, Copy)]
enum Fault {
    Read { null: bool, property: &'static str },
    Method(&'static str),
    Coerce,
}

impl Fault {
    // render the exact legacy warning or rejection cause
    fn rendered(self) -> String {
        match self {
            Self::Read { null, property } => {
                let value = if null { "null" } else { "undefined" };
                format!("TypeError: Cannot read properties of {value} (reading '{property}')")
            }
            Self::Method(expression) => format!("TypeError: {expression} is not a function"),
            Self::Coerce => "TypeError: Cannot convert object to primitive value".into(),
        }
    }
}

enum Cut {
    Payload(Fault),
    Boundary(Error),
}

type Step<T> = Result<T, Cut>;

struct Shape<'a, J, S> {
    json: &'a J,
    zone: &'a S,
    now_ms: i64,
    limits: Limits,
}

impl<J: Json, S: Lookup> Shape<'_, J, S> {
    // test the distinction between nullish and merely falsy json values
    fn nullish(&self, node: Option<J::Node>) -> bool {
        node.is_none_or(|node| self.json.kind(node) == Kind::Null)
    }

    // check ECMAScript truthiness before any interpolation
    fn truthy(&self, node: Option<J::Node>) -> bool {
        // an absent field behaves like undefined to the source guard
        let Some(node) = node else {
            return false;
        };
        match self.json.kind(node) {
            Kind::Null => false,
            Kind::Bool(value) => value,
            Kind::Number(value) => value != 0.0 && !value.is_nan(),
            Kind::String(value) => !value.is_empty(),
            Kind::Array | Kind::Object => true,
        }
    }

    // report the property that was about to be read from a nullish value
    fn property(&self, node: Option<J::Node>, name: &'static str) -> Step<Option<J::Node>> {
        match node {
            Some(node) if self.json.kind(node) != Kind::Null => Ok(self.json.field(node, name)),
            _ => Err(Cut::Payload(Fault::Read {
                null: node.is_some(),
                property: name,
            })),
        }
    }

    // distinguish absent optional arrays from invalid array method receivers
    fn array(
        &self,
        node: Option<J::Node>,
        optional: bool,
        method: &'static str,
        rendered: &'static str,
    ) -> Step<Option<(J::Node, usize)>> {
        // optional chaining and nullish coalescing admit only these absent inputs
        if self.nullish(node) {
            return if optional {
                Ok(None)
            } else {
                Err(Cut::Payload(Fault::Read {
                    null: node.is_some(),
                    property: method,
                }))
            };
        }
        let node = node.ok_or(Cut::Boundary(Error::InvalidView))?;
        // an array view must have a known count, not silently behave as empty
        if self.json.kind(node) != Kind::Array {
            return Err(Cut::Payload(Fault::Method(rendered)));
        }
        let length = self
            .json
            .array_len(node)
            .ok_or(Cut::Boundary(Error::InvalidView))?;
        Ok(Some((node, length)))
    }

    // visit one item of the decoder's dense array view
    fn element(&self, array: J::Node, index: usize) -> Step<J::Node> {
        self.json
            .array_item(array, index)
            .ok_or(Cut::Boundary(Error::InvalidView))
    }

    // make only the implicit primitive conversion actually used at this point
    fn text(&self, node: Option<J::Node>) -> Step<Text<'_>> {
        coerce(self.json, node, self.limits.coercion).map_err(|error| match error {
            js_json_text::Error::Uncoercible => Cut::Payload(Fault::Coerce),
            error => Cut::Boundary(Error::Coercion(error)),
        })
    }

    // decode the legacy string coercion used by the iso regular expression
    fn time(&self, node: Option<J::Node>) -> Step<Start> {
        // the source parser does not coerce null or undefined
        if self.nullish(node) {
            return Ok(Start::Invalid);
        }
        decode(self.zone, self.now_ms, self.text(node)?.as_str())
            .map_err(|error| Cut::Boundary(Error::Clock(error)))
    }

    // admit a row only while the decoder's explicit budget can contain it
    fn push<T>(&self, rows: &mut Vec<T>, row: T) -> Step<()> {
        // a local limit is not a recoverable provider payload warning
        if rows.len() == self.limits.records || rows.try_reserve(1).is_err() {
            return Err(Cut::Boundary(Error::Limit));
        }
        rows.push(row);
        Ok(())
    }

    // apply the strictly numeric mariners id comparison
    fn mariners_home(&self, game: J::Node) -> Step<bool> {
        let teams = self.property(Some(game), "teams")?;
        let home = self.property(teams, "home")?;
        let team = self.property(home, "team")?;
        let id = self.property(team, "id")?;
        Ok(id.is_some_and(|id| self.json.kind(id) == Kind::Number(f64::from(MARINERS_ID))))
    }

    // project one game after the complete date-level filter was evaluated
    fn mariners_row(&self, game: J::Node) -> Step<MlbGame> {
        let start = self.time(self.property(Some(game), "gameDate")?)?;
        let game_pk = self.text(self.property(Some(game), "gamePk")?)?;
        let teams = self.property(Some(game), "teams")?;
        let away = self.property(teams, "away")?;
        let team = self.property(away, "team")?;
        let name = self.text(self.property(team, "name")?)?;
        Ok(MlbGame {
            home_id: MARINERS_ID,
            game_pk: game_pk.into_owned(),
            start,
            away_name: name.into_owned(),
        })
    }

    // traverse dates and keep JS filter errors ahead of any map in that date
    fn mariners(&self, root: J::Node) -> Step<Vec<MlbGame>> {
        let mut rows = Vec::new();
        let dates = self.property(Some(root), "dates")?;
        let Some((dates, length)) =
            self.array(dates, true, "flatMap", "(schedule.dates ?? []).flatMap")?
        else {
            return Ok(rows);
        };
        // preserve both the outer provider order and the full filter before mapping
        for index in 0..length {
            let date = self.element(dates, index)?;
            let games = self.property(Some(date), "games")?;
            let Some((games, count)) = self.array(games, false, "filter", "date.games.filter")?
            else {
                return Err(Cut::Boundary(Error::InvalidView));
            };
            let mut selected = Vec::new();
            // evaluate every filter callback before mapping any selected game
            for index in 0..count {
                let game = self.element(games, index)?;
                // an away game must not touch game date, identity or opposing team
                if self.mariners_home(game)? {
                    self.push(&mut selected, game)?;
                }
            }
            // begin the map only after the filter completed successfully
            for game in selected {
                self.push(&mut rows, self.mariners_row(game)?)?;
            }
        }
        Ok(rows)
    }

    // preserve the nested short-circuit behavior of the two ESPN some calls
    fn espn_home(&self, event: J::Node) -> Step<bool> {
        let competitions = self.property(Some(event), "competitions")?;
        let Some((competitions, count)) =
            self.array(competitions, true, "some", "event.competitions?.some")?
        else {
            return Ok(false);
        };
        // a positive competition completes the outer some call immediately
        for index in 0..count {
            let competition = self.element(competitions, index)?;
            let competitors = self.property(Some(competition), "competitors")?;
            let Some((competitors, count)) =
                self.array(competitors, true, "some", "competition.competitors?.some")?
            else {
                continue;
            };
            // reject malformed earlier competitors but do not inspect a suffix after home
            for index in 0..count {
                let competitor = self.element(competitors, index)?;
                let designation = self.property(Some(competitor), "homeAway")?;
                // compare actual strings without implicit conversion
                if designation.is_some_and(|value| self.json.kind(value) == Kind::String("home")) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    // preserve per-record guard and field access order inside the esports callback
    fn espn_event(&self, window: Window<'_>, event: J::Node) -> Step<Option<EspnGame>> {
        let id = self.property(Some(event), "id")?;
        // do not inspect the rest of a falsy-id event
        if !self.truthy(id) {
            return Ok(None);
        }
        let date = self.property(Some(event), "date")?;
        // absent dates and events not marked home never read the title
        if !self.truthy(date) || !self.espn_home(event)? {
            return Ok(None);
        }
        let start = self.time(date)?;
        // the legacy updater evaluates absolute bounds before building a row
        if !window.includes(start) {
            return Ok(None);
        }
        let id = self.text(id)?.into_owned();
        let name = self.title(self.property(Some(event), "name")?)?;
        Ok(Some(EspnGame {
            id: Some(id),
            start: Some(start),
            home: true,
            name,
        }))
    }

    // keep nonstring title kinds for the actual persistence boundary
    fn title(&self, node: Option<J::Node>) -> Step<Option<OwnedTitle>> {
        Ok(match node.map(|value| (value, self.json.kind(value))) {
            None | Some((_, Kind::Null)) => None,
            Some((_, Kind::String(value))) => Some(OwnedTitle::Text(value.to_owned())),
            Some((node, Kind::Number(_))) => {
                Some(OwnedTitle::Number(self.text(Some(node))?.into_owned()))
            }
            Some((_, Kind::Bool(value))) => Some(OwnedTitle::Bool(value)),
            Some((_, Kind::Array)) => Some(OwnedTitle::Array),
            Some((_, Kind::Object)) => Some(OwnedTitle::Object),
        })
    }

    // add accepted rows immediately so an espn shape error keeps the prefix
    fn espn_rows(&self, window: Window<'_>, root: J::Node, rows: &mut Vec<EspnGame>) -> Step<()> {
        let events = self.property(Some(root), "events")?;
        let Some((events, count)) =
            self.array(events, true, "forEach", "(schedule.events ?? []).forEach")?
        else {
            return Ok(());
        };
        // preserve callback order and stop at the first source evaluation error
        for index in 0..count {
            let event = self.element(events, index)?;
            // only passing events enter the serial persistence input
            if let Some(game) = self.espn_event(window, event)? {
                self.push(rows, game)?;
            }
        }
        Ok(())
    }
}

// translate a fatal mlb payload exception without sending a partial reply
pub fn mlb<J: Json>(
    json: &J,
    root: J::Node,
    zone: &impl Lookup,
    now_ms: i64,
    limits: Limits,
) -> Result<Reply, Error> {
    let shape = Shape {
        json,
        zone,
        now_ms,
        limits,
    };
    match shape.mariners(root) {
        Ok(games) => Ok(Reply::Mlb(games)),
        Err(Cut::Payload(fault)) => Ok(Reply::Failed(fault.rendered())),
        Err(Cut::Boundary(error)) => Err(error),
    }
}

// translate an espn payload exception alongside the prefix from that year
pub fn espn<J: Json>(
    json: &J,
    root: J::Node,
    zone: &impl Lookup,
    now_ms: i64,
    window: Window<'_>,
    limits: Limits,
) -> Result<Reply, Error> {
    let shape = Shape {
        json,
        zone,
        now_ms,
        limits,
    };
    let mut games = Vec::new();
    let partial_failure = match shape.espn_rows(window, root, &mut games) {
        Ok(()) => None,
        Err(Cut::Payload(fault)) => Some(fault.rendered()),
        Err(Cut::Boundary(error)) => return Err(error),
    };
    Ok(Reply::Espn {
        games,
        partial_failure,
    })
}

#[cfg(test)]
#[path = "sports_provider_shape_tests.rs"]
mod tests;
