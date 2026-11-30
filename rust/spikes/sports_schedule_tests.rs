use super::*;
use demand_event_persist::{Action as WriteAction, Reply as WriteReply, Title, Writer};

// provide resolved endpoints without relying on the test process timezone
fn window(to_year: i32) -> Window<'static> {
    Window {
        from_date: "2025-01-02",
        to_date: "2025-01-04",
        from_ms: 100,
        to_ms: 200,
        from_year: 2025,
        to_year,
    }
}

// inspect a pending request and keep a single canonical accept value
fn request(job: &mut Job<'_>, expected: Key) -> String {
    let Action::Request { key, url, accept } = job.poll() else {
        panic!("expected a request")
    };
    assert_eq!(key, expected);
    assert_eq!(accept, "application/json");
    url
}

// drain the initial four lanes before permitting a synthetic settlement
fn start_lanes(job: &mut Job<'_>, games: Vec<MlbGame>, year: i32) {
    request(job, Key::Mlb);
    job.settle(Key::Mlb, Reply::Mlb(games)).unwrap();
    // verify that all lane starts are released without completing any
    for team in Team::ORDERED {
        request(job, Key::Espn { team, year });
    }
    assert!(matches!(job.poll(), Action::Pending));
}

// build a typed decoded home record
fn game(id: &str, start: Start, name: Option<&str>) -> EspnGame {
    EspnGame {
        id: (!id.is_empty()).then(|| id.to_owned()),
        start: Some(start),
        home: true,
        name: name.map(|name| OwnedTitle::Text(name.to_owned())),
    }
}

// finish an espn request with no decoding error
fn settle(job: &mut Job<'_>, team: Team, year: i32, games: Vec<EspnGame>) {
    job.settle(
        Key::Espn { team, year },
        Reply::Espn {
            games,
            partial_failure: None,
        },
    )
    .unwrap();
}

#[test]
// reject unsolicited replies and preserve exact url query escaping
fn mlb_starts_alone() {
    let mut job = Job::new(
        Window {
            from_date: "+010000-01-01",
            ..window(2025)
        },
        10,
    );
    assert_eq!(job.settle(Key::Mlb, Reply::Mlb(vec![])), Err(ProtocolError));
    assert_eq!(
        request(&mut job, Key::Mlb),
        "https://statsapi.mlb.com/api/v1/schedule?endDate=2025-01-04&sportId=1&startDate=%2B010000-01-01&teamId=136"
    );
    assert!(matches!(job.poll(), Action::Pending));
    assert_eq!(
        job.settle(
            Key::Espn {
                team: Team::Nfl,
                year: 2025
            },
            Reply::Failed("not sent".into())
        ),
        Err(ProtocolError)
    );
}

#[test]
// stop immediately if the prerequisite provider fails
fn mlb_failure_is_terminal() {
    let mut job = Job::new(window(2025), 10);
    request(&mut job, Key::Mlb);
    job.settle(Key::Mlb, Reply::Failed("Error: fixture read".into()))
        .unwrap();
    assert!(matches!(
        job.poll(),
        Action::Failed {
            phase: Phase::Mlb,
            cause: "Error: fixture read"
        }
    ));
    assert_eq!(job.persisted(Ok(())), Err(ProtocolError));
}

#[test]
// keep team order and original window semantics across completion order
fn stable_join_projects_to_the_existing_writer_contract() {
    let mut job = Job::new(window(2025), 10);
    start_lanes(
        &mut job,
        vec![
            MlbGame {
                home_id: 1,
                game_pk: "1".into(),
                start: Start::Millis(100),
                away_name: "discard".into(),
            },
            MlbGame {
                home_id: 136,
                game_pk: "2".into(),
                start: Start::Millis(10),
                away_name: "Visitors".into(),
            },
        ],
        2025,
    );
    settle(
        &mut job,
        Team::Wnba,
        2025,
        vec![game("20", Start::Millis(200), Some(""))],
    );
    settle(
        &mut job,
        Team::Mls,
        2025,
        vec![game("late", Start::Millis(201), None)],
    );
    settle(
        &mut job,
        Team::Nhl,
        2025,
        vec![game("", Start::Millis(100), None)],
    );
    settle(
        &mut job,
        Team::Nfl,
        2025,
        vec![
            game("15", Start::Millis(100), None),
            game("16", Start::Invalid, Some("Invalid but present")),
        ],
    );
    let Action::Persist(rows) = job.poll() else {
        panic!("expected persistence")
    };
    let events: Vec<_> = rows.iter().map(Row::event).collect();
    assert_eq!(
        events.iter().map(|row| row.source_id).collect::<Vec<_>>(),
        ["mlb-2", "nfl-15", "nfl-16", "wnba-20"]
    );
    assert_eq!(events[0].title, Title::Text("Visitors at Seattle Mariners"));
    assert_eq!(events[0].starts_at, 0.01);
    assert_eq!(events[1].title, Title::Text("Seattle Seahawks home game"));
    assert_eq!(events[1].ends_at, 14_400.1);
    assert!(events[2].starts_at.is_nan() && events[2].ends_at.is_nan());
    assert_eq!(events[3].title, Title::Text(""));
    assert_eq!(events[3].starts_at, 0.2);
    let mut writer = Writer::new(&events);
    assert!(matches!(
        writer.action(),
        WriteAction::Select {
            source: "mlb-stats-api",
            source_id: "mlb-2"
        }
    ));
    writer.reply::<()>(WriteReply::Selected(None)).unwrap();
    assert!(matches!(writer.action(), WriteAction::Insert(_)));
    assert!(matches!(job.poll(), Action::Pending));
    job.persisted(Ok(())).unwrap();
    assert!(matches!(job.poll(), Action::Done { events_written: 4 }));
}

#[test]
// keep emitted prefix rows when a year warns and continue only to the endpoint year
fn warn_before_next_year_with_partial_results() {
    let mut job = Job::new(window(2027), 10);
    start_lanes(&mut job, vec![], 2025);
    job.settle(
        Key::Espn {
            team: Team::Nhl,
            year: 2025,
        },
        Reply::Espn {
            games: vec![game("before", Start::Millis(100), None)],
            partial_failure: Some("TypeError: fixture decode".into()),
        },
    )
    .unwrap();
    assert!(matches!(
        job.poll(),
        Action::Warn {
            team: Team::Nhl,
            message
        } if message == "Skipped Seattle Kraken schedule: TypeError: fixture decode"
    ));
    request(
        &mut job,
        Key::Espn {
            team: Team::Nhl,
            year: 2027,
        },
    );
    let reply = Reply::Failed("obsolete".into());
    assert_eq!(
        job.settle(
            Key::Espn {
                team: Team::Nhl,
                year: 2025
            },
            reply
        ),
        Err(ProtocolError)
    );
    settle(&mut job, Team::Nhl, 2027, vec![]);
    // finish the other three lanes with exactly two endpoint years each
    for team in [Team::Wnba, Team::Mls, Team::Nfl] {
        settle(&mut job, team, 2025, vec![]);
        request(&mut job, Key::Espn { team, year: 2027 });
        settle(&mut job, team, 2027, vec![]);
    }
    assert!(
        matches!(job.poll(), Action::Persist(rows) if rows[0].event().source_id == "nhl-before")
    );
    job.persisted(Err("Error: fixture insert".into())).unwrap();
    assert!(matches!(
        job.poll(),
        Action::Failed {
            phase: Phase::Persist,
            cause: "Error: fixture insert"
        }
    ));
}

#[test]
// stop a local quota failure before issuing a write or another provider request
fn row_limit_does_not_persist_partial_output() {
    let mut job = Job::new(window(2025), 0);
    request(&mut job, Key::Mlb);
    job.settle(
        Key::Mlb,
        Reply::Mlb(vec![MlbGame {
            home_id: 136,
            game_pk: "1".into(),
            start: Start::Invalid,
            away_name: "visitors".into(),
        }]),
    )
    .unwrap();
    assert!(matches!(job.poll(), Action::Limit));
    assert_eq!(job.persisted(Ok(())), Err(ProtocolError));
}
