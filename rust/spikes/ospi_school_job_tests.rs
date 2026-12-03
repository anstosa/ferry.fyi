use super::*;

struct Calendar;

impl PacificCalendar for Calendar {
    // supply synthetic exact day bounds and one pre-epoch final millisecond
    fn day(&self, date: Date) -> Option<DayBounds> {
        let day = if date
            == (Date {
                year: 1969,
                month: 12,
                day: 31,
            }) {
            -1
        } else {
            i64::from(date.year) * 400 + i64::from(date.month) * 32 + i64::from(date.day)
        };
        let start_ms = day * 86_400_000;
        Some(DayBounds {
            start_ms,
            end_ms: start_ms + 86_399_999,
        })
    }
}

// set explicit test capacities without imposing production policy
fn limits() -> Limits {
    Limits {
        years: 4,
        ranges: 12,
        school: school::Limits {
            ingress: html_ingress_utf8::DecodeLimits {
                received_bytes: 256,
                text_bytes: 256,
            },
            formatter: html_native_formatter::Limits {
                lexer: html_native_lexer::Limits {
                    input_bytes: 256,
                    events: 64,
                    attributes: 32,
                    retained_bytes: 256,
                },
                postlexical: html_formatter_postlexical::Limits {
                    stack: html_text_stack::Limits {
                        tokens: 64,
                        callbacks: 128,
                        input_bytes: 256,
                        open_tags: 16,
                        foreign_contexts: 16,
                    },
                    tree: html_formatter_home_tree::Limits {
                        events: 128,
                        nodes: 64,
                        bytes: 256,
                        attributes: 32,
                        depth: 16,
                    },
                },
                document: html_nowrap_document::Limits {
                    depth: 16,
                    visits: 128,
                    layout: html_nowrap_layout::Limits {
                        depth: 16,
                        events: 128,
                        input_bytes: 256,
                        output_bytes: 256,
                    },
                },
            },
            matches: 16,
            unique_ranges: 8,
        },
    }
}

// include all fixture events without relying on actual wall time
fn wide() -> Window {
    Window {
        from_ms: i64::MIN,
        to_ms: i64::MAX,
    }
}

#[test]
// request the cleanup before the next fetch and stop on a later transport error
fn cleanup_is_not_deferred_until_all_fetches_succeed() {
    let mut job = Job::new(&[2024, 2025], wide(), &Calendar, limits()).expect("bounded job");
    assert_eq!(
        job.action(),
        Action::Fetch {
            year: 2024,
            url: "https://ospi.k12.wa.us/about-ospi/about-school-districts/2024-25-school-breaks",
            accept: "text/html",
        }
    );
    job.accept(Answer::Response {
        status: 200,
        body: b"12/22-1/2",
    })
    .expect("parse collected body");
    let Action::Cleanup(clean) = job.action() else {
        panic!("expected official cleanup")
    };
    assert_eq!(clean.year, 2024);
    assert_eq!(
        clean.sources,
        ["generated-school-breaks", "ospi-school-breaks"]
    );
    job.accept(Answer::Cleaned).expect("acknowledge cleanup");
    assert!(matches!(job.action(), Action::Fetch { year: 2025, .. }));
    assert!(matches!(
        job.accept(Answer::Failed(Effect::Fetch)),
        Err(Error::External(Effect::Fetch))
    ));
    assert_eq!(job.action(), Action::Stopped);
}

#[test]
// do not resolve event times until the entire fetch/cleanup loop has finished
fn calendar_projection_failure_does_not_preempt_an_earlier_cleanup() {
    struct CleanupOnly;
    impl PacificCalendar for CleanupOnly {
        // give only the august boundaries, not dates used in output rows
        fn day(&self, date: Date) -> Option<DayBounds> {
            if date.month == 8 && date.day == 1 {
                Calendar.day(date)
            } else {
                None
            }
        }
    }
    let mut job = Job::new(&[2024, 2025], wide(), &CleanupOnly, limits()).expect("bounded job");
    job.accept(Answer::Response {
        status: 200,
        body: b"12/22-1/2",
    })
    .expect("first fetched and parsed");
    assert!(matches!(job.action(), Action::Cleanup(clean) if clean.year == 2024));
    job.accept(Answer::Cleaned).expect("acknowledge cleanup");
    assert!(matches!(job.action(), Action::Fetch { year: 2025, .. }));
    assert!(matches!(
        job.accept(Answer::Response {
            status: 404,
            body: b""
        }),
        Err(Error::Calendar(Date {
            year: 2024,
            month: 12,
            day: 22
        }))
    ));
    assert_eq!(job.action(), Action::Stopped);
}

#[test]
// prefer the status boundary to attempting to decode an unsuccessful body's bytes
fn unsuccessful_body_is_never_admitted() {
    let mut caps = limits();
    caps.school.ingress.received_bytes = 0;
    let mut job = Job::new(&[2025], wide(), &Calendar, caps).expect("bounded job");
    job.accept(Answer::Response {
        status: 503,
        body: b"12/22-1/2",
    })
    .expect("non-ok status ignores body");
    let Action::Persist(rows) = job.action() else {
        panic!("expected generated rows")
    };
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row.source == Source::Generated));
    job.accept(Answer::Persisted)
        .expect("acknowledge persistence");
    assert_eq!(
        job.action(),
        Action::Complete(Summary {
            events_written: 3,
            official_events: 0
        })
    );
}

#[test]
// retain the exact strict window comparison including a zero-width interior window
fn last_millisecond_and_equal_window_are_distinct() {
    let bounds = Calendar
        .day(Date {
            year: 2026,
            month: 4,
            day: 6,
        })
        .expect("fixture day");
    for (from, to, length) in [
        (bounds.end_ms, bounds.end_ms + 1, 0),
        (bounds.start_ms + 1, bounds.start_ms + 1, 1),
        (bounds.start_ms + 2, bounds.start_ms + 1, 0),
    ] {
        let mut job = Job::new(
            &[2025],
            Window {
                from_ms: from,
                to_ms: to,
            },
            &Calendar,
            limits(),
        )
        .expect("bounded job");
        job.accept(Answer::Response {
            status: 200,
            body: b"4/6-4/6",
        })
        .expect("parse official day");
        assert!(matches!(job.action(), Action::Cleanup(_)));
        job.accept(Answer::Cleaned).expect("acknowledge cleanup");
        assert!(matches!(job.action(), Action::Persist(rows) if rows.len() == length));
        job.accept(Answer::Persisted)
            .expect("acknowledge persistence");
        assert_eq!(
            job.action(),
            Action::Complete(Summary {
                events_written: length,
                official_events: 1
            })
        );
    }
}

#[test]
// floor negative milliseconds rather than truncating toward zero
fn pre_epoch_last_millisecond_maps_to_negative_one() {
    let mut job = Job::new(&[1969], wide(), &Calendar, limits()).expect("bounded job");
    job.accept(Answer::Response {
        status: 200,
        body: b"12/31/1969-12/31/1969",
    })
    .expect("parse official day");
    job.accept(Answer::Cleaned).expect("acknowledge cleanup");
    let Action::Persist(rows) = job.action() else {
        panic!("expected selected rows")
    };
    assert_eq!(rows[0].ends_at, -1);
    assert_eq!(rows[0].starts_at, -86_400);
    assert_eq!(
        rows[0].source_id,
        "ospi-school-breaks-winter-1969-12-31-1969-12-31"
    );
}

#[test]
// even an empty job calls persistence and completion requires its acknowledgement
fn empty_job_persists_and_preserves_terminal_summary() {
    let mut job = Job::new(&[], wide(), &Calendar, limits()).expect("empty school-year sequence");
    assert_eq!(job.action(), Action::Persist(&[]));
    job.accept(Answer::Persisted)
        .expect("acknowledge empty persistence");
    assert!(matches!(
        job.accept(Answer::Persisted),
        Err(Error::UnexpectedAnswer)
    ));
    assert_eq!(
        job.action(),
        Action::Complete(Summary {
            events_written: 0,
            official_events: 0
        })
    );
}

#[test]
// refuse results that do not correspond to the current requested action
fn wrong_effect_response_cannot_advance_the_job() {
    let mut job = Job::new(&[2025], wide(), &Calendar, limits()).expect("bounded job");
    assert!(matches!(
        job.accept(Answer::Cleaned),
        Err(Error::UnexpectedAnswer)
    ));
    assert_eq!(job.action(), Action::Stopped);
}

#[test]
// bound the resolved sequence and the pending range list
fn admission_limits_fail_before_subsequent_effects() {
    assert!(matches!(
        Job::new(&[2025, 2025], wide(), &Calendar, limits()),
        Err(Error::InvalidYears)
    ));
    let mut caps = limits();
    caps.years = 0;
    assert!(matches!(
        Job::new(&[2025], wide(), &Calendar, caps),
        Err(Error::YearLimit)
    ));
    caps.years = 1;
    caps.ranges = 2;
    let mut job = Job::new(&[2025], wide(), &Calendar, caps).expect("bounded job");
    assert!(matches!(
        job.accept(Answer::Response {
            status: 503,
            body: b""
        }),
        Err(Error::RangeLimit)
    ));
    assert_eq!(job.action(), Action::Stopped);
}
