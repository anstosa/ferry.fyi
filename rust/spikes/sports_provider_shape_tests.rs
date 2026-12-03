use super::*;
use ospi_school_window::{OffsetSource, Zone};

#[derive(Clone, Copy)]
enum Value<'a> {
    Null,
    Bool(bool),
    Number(f64),
    String(&'a str),
    Array(&'a [Value<'a>]),
    Object(&'a [(&'a str, Value<'a>)]),
}

struct Tree<'a>(&'a Value<'a>);

impl<'a> Json for Tree<'a> {
    type Node = &'a Value<'a>;

    // classify only the independently declared json values
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match node {
            Value::Null => Kind::Null,
            Value::Bool(value) => Kind::Bool(*value),
            Value::Number(value) => Kind::Number(*value),
            Value::String(value) => Kind::String(value),
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    // expose fields without synthesizing missing children
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match node {
            Value::Object(fields) => fields
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    // report the exact number of array children
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match node {
            Value::Array(children) => Some(children.len()),
            _ => None,
        }
    }

    // select one dense array child
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match node {
            Value::Array(children) => children.get(index),
            _ => None,
        }
    }
}

struct Pacific;

impl OffsetSource for Pacific {
    // provide a fixed test offset for the one admitted zone
    fn offset_seconds(&self, name: &str, _: i64) -> Option<i32> {
        (name == "America/Los_Angeles").then_some(-28_800)
    }
}

impl Lookup for Pacific {
    // reject names that are outside this unit's fixture
    fn named_zone<'a>(&self, _: &'a str) -> Result<Option<Zone<'a>>, sports_provider_iso::Error> {
        Err(sports_provider_iso::Error::UnknownZone)
    }
}

const VALID_HOME: Value<'static> = Value::Object(&[(
    "competitors",
    Value::Array(&[
        Value::Object(&[("homeAway", Value::String("home"))]),
        Value::Null,
    ]),
)]);
const IMPLICIT_TITLE_HOME: Value<'static> = Value::Object(&[
    ("id", Value::Array(&[])),
    ("date", Value::String("not-iso")),
    ("competitions", Value::Array(&[VALID_HOME, Value::Null])),
]);
const START: i64 = 1_767_225_600_000;

// keep fixture caps explicit instead of applying production policy
fn limits(records: usize) -> Limits {
    Limits {
        records,
        coercion: js_json_text::Limits {
            bytes: 4096,
            depth: 16,
            visits: 1024,
        },
    }
}

// keep the result fixture independent from any interval resolver
fn window() -> Window<'static> {
    Window {
        from_date: "2026-01-01",
        to_date: "2026-01-02",
        from_ms: START,
        to_ms: START + 86_400_000,
        from_year: 2026,
        to_year: 2026,
    }
}

#[test]
// keep interpolation and selection distinct for equal-looking values
fn mlb_strict_identity_and_undefined_interpolation() {
    let root = Value::Object(&[(
        "dates",
        Value::Array(&[Value::Object(&[(
            "games",
            Value::Array(&[
                Value::Object(&[(
                    "teams",
                    Value::Object(&[(
                        "home",
                        Value::Object(&[("team", Value::Object(&[("id", Value::String("136"))]))]),
                    )]),
                )]),
                Value::Object(&[(
                    "teams",
                    Value::Object(&[
                        (
                            "home",
                            Value::Object(&[(
                                "team",
                                Value::Object(&[("id", Value::Number(136.0))]),
                            )]),
                        ),
                        ("away", Value::Object(&[("team", Value::Object(&[]))])),
                    ]),
                )]),
            ]),
        )])]),
    )]);
    let tree = Tree(&root);
    let Ok(Reply::Mlb(games)) = mlb(&tree, tree.0, &Pacific, START, limits(8)) else {
        panic!("expected mlb data")
    };
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].game_pk, "undefined");
    assert_eq!(games[0].away_name, "undefined");
    assert_eq!(games[0].start, Start::Invalid);
}

#[test]
// honor the full filter pass before the earlier accepted row's away access
fn mlb_reports_later_filter_fault_before_map_fault() {
    let home = Value::Object(&[(
        "home",
        Value::Object(&[("team", Value::Object(&[("id", Value::Number(136.0))]))]),
    )]);
    let games = [
        Value::Object(&[("teams", home)]),
        Value::Object(&[("teams", Value::Null)]),
    ];
    let root = Value::Object(&[(
        "dates",
        Value::Array(&[Value::Object(&[("games", Value::Array(&games))])]),
    )]);
    let tree = Tree(&root);
    assert!(matches!(
        mlb(&tree, tree.0, &Pacific, START, limits(8)),
        Ok(Reply::Failed(cause)) if cause == "TypeError: Cannot read properties of null (reading 'home')"
    ));
}

#[test]
// preserve the prefix and treat a truthy empty array id as an empty interpolation
fn espn_short_circuits_then_keeps_prefix() {
    let root = Value::Object(&[(
        "events",
        Value::Array(&[
            Value::Object(&[
                ("id", Value::Bool(false)),
                ("competitions", Value::Object(&[])),
            ]),
            IMPLICIT_TITLE_HOME,
            Value::Null,
            IMPLICIT_TITLE_HOME,
        ]),
    )]);
    let tree = Tree(&root);
    let Ok(Reply::Espn {
        games,
        partial_failure,
    }) = espn(&tree, tree.0, &Pacific, START, window(), limits(8))
    else {
        panic!("expected espn prefix")
    };
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].id.as_deref(), Some(""));
    assert_eq!(games[0].start, Some(Start::Invalid));
    assert_eq!(games[0].name, None);
    assert_eq!(
        partial_failure.as_deref(),
        Some("TypeError: Cannot read properties of null (reading 'id')")
    );
}

#[test]
// check the range before reading the provider's unchanged title kind
fn espn_title_kind_survives_only_after_the_time_guard() {
    // vary the time without changing the provider's nontext name
    for (iso, accepted) in [("2026-01-01T00:00Z", true), ("2025-12-31T23:59Z", false)] {
        let root = Value::Object(&[(
            "events",
            Value::Array(&[Value::Object(&[
                ("id", Value::String("fixture")),
                ("date", Value::String(iso)),
                ("competitions", Value::Array(&[VALID_HOME])),
                ("name", Value::Bool(true)),
            ])]),
        )]);
        let tree = Tree(&root);
        let Ok(Reply::Espn {
            games,
            partial_failure: None,
        }) = espn(&tree, tree.0, &Pacific, START, window(), limits(8))
        else {
            panic!("expected the unchanged provider kind without a warning")
        };
        assert_eq!(games.len(), usize::from(accepted));
        // accepted nontext names do not become defaults or text during provider traversal
        if accepted {
            assert_eq!(games[0].name, Some(OwnedTitle::Bool(true)));
        }
    }
}

#[test]
// report a local cap without inventing an upstream warning
fn row_cap_is_local_to_the_adapter() {
    let root = Value::Object(&[("events", Value::Array(&[IMPLICIT_TITLE_HOME]))]);
    let tree = Tree(&root);
    assert!(matches!(
        espn(&tree, tree.0, &Pacific, START, window(), limits(0)),
        Err(Error::Limit)
    ));
}

#[test]
// route a composite title through the provider and fail only at serial persistence
fn unchanged_title_kind_can_fail_persistence_after_a_prior_write() {
    use demand_event_persist::{
        Action as WriteAction, Error as WriteError, Phase as WritePhase, Reply as WriteReply,
        TITLE_VALIDATION_MESSAGE, Title, Writer,
    };
    use sports_schedule::{Action, Job, Key, Phase, Team};

    // order a valid boolean title before an invalid array title
    fn home(name: Value<'static>, id: &'static str) -> [(&'static str, Value<'static>); 4] {
        [
            ("id", Value::String(id)),
            ("date", Value::String("2026-01-01T00:00Z")),
            ("competitions", Value::Array(&[VALID_HOME])),
            ("name", name),
        ]
    }
    let first = home(Value::Bool(true), "boolean");
    let second = home(Value::Array(&[]), "array");
    let root = Value::Object(&[(
        "events",
        Value::Array(&[Value::Object(&first), Value::Object(&second)]),
    )]);
    let tree = Tree(&root);
    let mut job = Job::new(window(), 8);
    assert!(matches!(job.poll(), Action::Request { key: Key::Mlb, .. }));
    job.settle(Key::Mlb, Reply::Mlb(vec![])).unwrap();
    let mut keys = Vec::new();
    // dispatch all coordinator requests before providing the independent replies
    while let Action::Request { key, .. } = job.poll() {
        keys.push(key);
    }
    assert_eq!(keys.len(), 4);
    // admit the raw title kinds only in the fixture lane
    for key in keys {
        let reply = if matches!(
            key,
            Key::Espn {
                team: Team::Nfl,
                ..
            }
        ) {
            espn(&tree, tree.0, &Pacific, START, window(), limits(8)).unwrap()
        } else {
            Reply::Espn {
                games: vec![],
                partial_failure: None,
            }
        };
        job.settle(key, reply).unwrap();
    }
    let Action::Persist(rows) = job.poll() else {
        panic!("expected the unchanged batch without a provider warning")
    };
    let events: Vec<_> = rows.iter().map(sports_schedule::Row::event).collect();
    let mut writer = Writer::new(&events);
    writer.reply::<()>(WriteReply::Selected(None)).unwrap();
    assert!(matches!(
        writer.action(),
        WriteAction::Insert(row) if row.title == Title::Bool(true) && row.title.postgres_text() == Some("true")
    ));
    writer.reply::<()>(WriteReply::Written).unwrap();
    assert!(matches!(
        writer.action(),
        WriteAction::Select {
            source_id: "nfl-array",
            ..
        }
    ));
    assert_eq!(
        writer.reply::<()>(WriteReply::Selected(None)),
        Err(WriteError::InvalidTitle {
            phase: WritePhase::Insert
        })
    );
    assert!(matches!(writer.action(), WriteAction::Stopped));
    job.persisted(Err(TITLE_VALIDATION_MESSAGE.into())).unwrap();
    assert!(matches!(
        job.poll(),
        Action::Failed {
            phase: Phase::Persist,
            cause: TITLE_VALIDATION_MESSAGE
        }
    ));
}

#[test]
// use native number text for midpoint ids and exponent titles
fn number_text_is_produced_from_the_decoded_bits() {
    let fixtures = [(
        "events",
        Value::Array(&[Value::Object(&[
            ("id", Value::Number(f64::from_bits(0x4300_0000_0000_0002))),
            ("date", Value::String("2026-01-01T00:00Z")),
            ("competitions", Value::Array(&[VALID_HOME])),
            ("name", Value::Number(1e21)),
        ])]),
    )];
    let root = Value::Object(&fixtures);
    let tree = Tree(&root);
    let Ok(Reply::Espn {
        games,
        partial_failure: None,
    }) = espn(&tree, tree.0, &Pacific, START, window(), limits(8))
    else {
        panic!("expected native numeric projections")
    };
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].id.as_deref(), Some("562949953421312.2"));
    assert_eq!(games[0].name, Some(OwnedTitle::Number("1e+21".into())));
}

#[test]
// propagate a local compound coercion limit without warning or dropping a row
fn compound_text_limit_is_not_an_espn_warning() {
    let root = Value::Object(&[(
        "events",
        Value::Array(&[Value::Object(&[
            ("id", Value::Array(&[Value::String("long")])),
            ("date", Value::String("2026-01-01T00:00Z")),
            ("competitions", Value::Array(&[VALID_HOME])),
        ])]),
    )]);
    let tree = Tree(&root);
    let mut caps = limits(8);
    // the date string fits but the nested id hits the additional traversal bound
    caps.coercion.depth = 0;
    assert!(matches!(
        espn(&tree, tree.0, &Pacific, START, window(), caps),
        Err(Error::Coercion(js_json_text::Error::DepthLimit))
    ));
}
