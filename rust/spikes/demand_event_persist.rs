//! Project the demand-event writer's serial database intents without a database.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EventType {
    SchoolBreak,
    Sports,
    SummerWeekend,
}

impl EventType {
    // preserve the model's text spelling
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SchoolBreak => "school-break",
            Self::Sports => "sports",
            Self::SummerWeekend => "summer-weekend",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Fields<'a, Seconds, Kind, Name = &'a str> {
    pub ends_at: Seconds,
    pub event_type: Kind,
    pub location: &'a str,
    pub pressure: f64,
    pub source: &'a str,
    pub source_id: &'a str,
    pub starts_at: Seconds,
    pub title: Name,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Title<'a> {
    Text(&'a str),
    // keep js kind distinct from its exact pg driver text projection
    Number(&'a str),
    Bool(bool),
    Array,
    Object,
}

impl<'a> Title<'a> {
    // project the accepted primitive through the existing driver text boundary
    pub const fn postgres_text(self) -> Option<&'a str> {
        match self {
            Self::Text(value) | Self::Number(value) => Some(value),
            Self::Bool(true) => Some("true"),
            Self::Bool(false) => Some("false"),
            Self::Array | Self::Object => None,
        }
    }
}

pub const TITLE_VALIDATION_MESSAGE: &str =
    "SequelizeValidationError: string violation: title cannot be an array or an object";

// keep the input's js number and title kinds until the writer actually uses them
pub type Event<'a> = Fields<'a, f64, EventType, Title<'a>>;

#[derive(Clone, Copy, Debug)]
pub struct Stored<'a> {
    pub id: i32,
    pub fields: Fields<'a, i32, &'a str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Field {
    EndsAt,
    EventType,
    Location,
    Pressure,
    Source,
    SourceId,
    StartsAt,
    Title,
}

impl Field {
    pub const ALL: [Self; 8] = [
        Self::EndsAt,
        Self::EventType,
        Self::Location,
        Self::Pressure,
        Self::Source,
        Self::SourceId,
        Self::StartsAt,
        Self::Title,
    ];

    // identify a single model field in the update mask
    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Value<'a> {
    Number(f64),
    Text(&'a str),
    NonTextTitle(Title<'a>),
}

impl Value<'_> {
    // match the model's equality for primitive values
    fn same(self, other: Self) -> bool {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a == b || (a.is_nan() && b.is_nan()),
            (Self::Text(a), Self::Text(b)) => a == b,
            _ => false,
        }
    }
}

impl<'a, Seconds: Copy + Into<f64>, Kind: Copy, Name: Copy> Fields<'a, Seconds, Kind, Name> {
    // read one comparable field without copying strings
    fn value_with(
        &self,
        field: Field,
        kind: impl FnOnce(Kind) -> &'a str,
        title: impl FnOnce(Name) -> Value<'a>,
    ) -> Value<'a> {
        match field {
            Field::EndsAt => Value::Number(self.ends_at.into()),
            Field::EventType => Value::Text(kind(self.event_type)),
            Field::Location => Value::Text(self.location),
            Field::Pressure => Value::Number(self.pressure),
            Field::Source => Value::Text(self.source),
            Field::SourceId => Value::Text(self.source_id),
            Field::StartsAt => Value::Number(self.starts_at.into()),
            Field::Title => title(self.title),
        }
    }
}

impl<'a> Event<'a> {
    // expose the exact input value for binding
    pub fn value(&self, field: Field) -> Value<'a> {
        self.value_with(
            field,
            |kind| kind.as_str(),
            |title| match title {
                Title::Text(value) => Value::Text(value),
                title => Value::NonTextTitle(title),
            },
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Changed(u8);

impl Changed {
    // identify changed fields against the row just read
    fn between(event: &Event<'_>, stored: &Stored<'_>) -> Option<Self> {
        let mut bits = 0;
        // compare each model field, including the returned identity
        for field in Field::ALL {
            let old = stored
                .fields
                .value_with(field, std::convert::identity, Value::Text);
            // leave a clean field out of the update
            if !event.value(field).same(old) {
                bits |= field.bit();
            }
        }
        (bits != 0).then_some(Self(bits))
    }

    // expose the changed model fields to the adapter
    pub const fn contains(self, field: Field) -> bool {
        self.0 & field.bit() != 0
    }

    // expose all changed fields to the offline witness
    pub const fn bits(self) -> u8 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Select,
    Insert,
    Update,
}

#[derive(Clone, Copy, Debug)]
pub enum Action<'a> {
    Select {
        source: &'a str,
        source_id: &'a str,
    },
    // create with a database-generated primary key
    Insert(&'a Event<'a>),
    // write only changed fields by the row's primary key
    Update {
        id: i32,
        changed: Changed,
        event: &'a Event<'a>,
    },
    Done,
    Stopped,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timestamps {
    pub created_at: Option<i64>,
    pub updated_at: i64,
}

impl Action<'_> {
    // map a single app-clock sample to the actual timestamp writes
    pub const fn timestamps(self, now_ms: i64) -> Option<Timestamps> {
        match self {
            Self::Insert(_) => Some(Timestamps {
                created_at: Some(now_ms),
                updated_at: now_ms,
            }),
            Self::Update { .. } => Some(Timestamps {
                created_at: None,
                updated_at: now_ms,
            }),
            Self::Select { .. } | Self::Done | Self::Stopped => None,
        }
    }
}

#[derive(Debug)]
pub enum Reply<'a, E> {
    Selected(Option<Stored<'a>>),
    // the legacy model accepts a successful update even if no rows remain
    Written,
    Failed(E),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    UnexpectedReply,
    External { phase: Phase, cause: E },
    InvalidTitle { phase: Phase },
}

// maintain exactly one acknowledged database action at a time
pub struct Writer<'a> {
    remaining: &'a [Event<'a>],
    action: Action<'a>,
}

impl<'a> Writer<'a> {
    // begin from the first source record without building a second batch
    pub fn new(events: &'a [Event<'a>]) -> Self {
        Self {
            remaining: events,
            action: Self::select_next(events),
        }
    }

    // expose the same intent until its one reply arrives
    pub const fn action(&self) -> Action<'a> {
        self.action
    }

    // prepare the next lookup without consuming an input
    fn select_next(events: &'a [Event<'a>]) -> Action<'a> {
        events.first().map_or(Action::Done, |event| Action::Select {
            source: event.source,
            source_id: event.source_id,
        })
    }

    // consume the acknowledged record before proceeding
    fn advance(&mut self, remaining: &'a [Event<'a>]) {
        self.remaining = remaining;
        self.action = Self::select_next(remaining);
    }

    // accept only replies in the phase that requested them
    pub fn reply<E>(&mut self, reply: Reply<'_, E>) -> Result<(), Error<E>> {
        // a terminal state has no outstanding record to acknowledge
        let Some((event, rest)) = self.remaining.split_first() else {
            return Err(Error::UnexpectedReply);
        };
        match (self.action, reply) {
            (Action::Select { .. }, Reply::Selected(None)) => {
                self.offer_write(Action::Insert(event), event.title, Phase::Insert)?;
            }
            (Action::Select { .. }, Reply::Selected(Some(row))) => {
                // skip a database write only when all model fields are unchanged
                if let Some(changed) = Changed::between(event, &row) {
                    self.offer_write(
                        Action::Update {
                            id: row.id,
                            changed,
                            event,
                        },
                        event.title,
                        Phase::Update,
                    )?;
                } else {
                    self.advance(rest);
                }
            }
            (Action::Insert(_) | Action::Update { .. }, Reply::Written) => self.advance(rest),
            (Action::Select { .. }, Reply::Failed(cause)) => {
                return self.stop(Phase::Select, cause);
            }
            (Action::Insert(_), Reply::Failed(cause)) => return self.stop(Phase::Insert, cause),
            (Action::Update { .. }, Reply::Failed(cause)) => {
                return self.stop(Phase::Update, cause);
            }
            _ => return Err(Error::UnexpectedReply),
        }
        Ok(())
    }

    // validate only a write selected after the identity read
    fn offer_write<E>(
        &mut self,
        action: Action<'a>,
        title: Title<'a>,
        phase: Phase,
    ) -> Result<(), Error<E>> {
        // arrays and objects fail model validation without reaching the driver
        if title.postgres_text().is_none() {
            self.halt();
            return Err(Error::InvalidTitle { phase });
        }
        self.action = action;
        Ok(())
    }

    // leave earlier acknowledged effects alone and retire the remaining inputs
    fn halt(&mut self) {
        self.remaining = &[];
        self.action = Action::Stopped;
    }

    // retain the exact failure phase and never issue a following action
    fn stop<E>(&mut self, phase: Phase, cause: E) -> Result<(), Error<E>> {
        self.halt();
        Err(Error::External { phase, cause })
    }
}

#[cfg(test)]
#[path = "demand_event_persist_tests.rs"]
mod tests;
