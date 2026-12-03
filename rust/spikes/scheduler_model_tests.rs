use super::calendar::{EVERY_MINUTE, tests as fixture};
use super::*;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any};

// give wall and elapsed samples independent values
fn clock(wall_ms: i64, elapsed_ms: u64) -> ClockSample {
    ClockSample {
        wall_ms,
        elapsed_ms,
    }
}

// use one ordinary minute-boundary test rule
fn minute(zone: Zone) -> Registration {
    Registration {
        rule: Rule::new(None, EVERY_MINUTE, 0).unwrap(),
        zone,
    }
}

// reinsert the missed slot rather than recomputing from the jumped wall time
#[test]
fn live_jump_uses_scheduled_stamp_but_fresh_registration_does_not_backfill() {
    let registrations = [minute(Zone::Process)];
    let utc = |_, _| fixture::fixed(0);
    let mut model = SchedulerModel::new(&registrations, clock(-100, 0), utc).unwrap();
    assert_eq!(model.poll(clock(300_000, 50)), Ok(None));
    assert_eq!(
        model.poll(clock(300_050, 100)),
        Ok(Some(Slot {
            registration: 0,
            wall_ms: 0,
        }))
    );
    assert_eq!(model.alarm(), Ok(Some(101)));
    assert_eq!(
        model.poll(clock(300_051, 101)),
        Ok(Some(Slot {
            registration: 0,
            wall_ms: 60_000,
        }))
    );
    let fresh = SchedulerModel::new(&registrations, clock(300_051, 0), utc).unwrap();
    assert_eq!(fresh.alarm(), Ok(Some(59_949)));
}

// never publish a partly scheduled model after an unresolved zone
#[test]
fn unresolved_zone_rejects_initial_registration() {
    let registrations = [minute(Zone::Process), minute(Zone::Pacific)];
    let plan = SchedulerModel::new(&registrations, clock(0, 0), |zone, _| match zone {
        Zone::Process => fixture::fixed(0),
        Zone::Pacific => None,
    });
    assert!(matches!(
        plan,
        Err(Hold::Calendar {
            registration: 1,
            cause: CalendarHold::MissingWindow,
        })
    ));
}

// withhold both the current occurrence and future alarms on successor failure
#[test]
fn failed_successor_makes_the_model_hold() {
    let registrations = [minute(Zone::Process)];
    let enabled = Cell::new(true);
    let mut model = SchedulerModel::new(&registrations, clock(0, 0), |_, _| {
        enabled.get().then(|| fixture::fixed(0).unwrap())
    })
    .unwrap();
    enabled.set(false);
    let reason = Hold::Calendar {
        registration: 0,
        cause: CalendarHold::MissingWindow,
    };
    assert_eq!(model.poll(clock(60_000, 60_000)), Err(reason));
    assert_eq!(model.alarm(), Err(reason));
    enabled.set(true);
    assert_eq!(model.poll(clock(120_000, 120_000)), Err(reason));
}

// propagate the original unwind without exposing partially advanced state
#[test]
fn interrupted_successor_cannot_resume_dispatch() {
    let registrations = [minute(Zone::Process)];
    let mut count = 0;
    let mut model = SchedulerModel::new(&registrations, clock(0, 0), |_, _| {
        count += 1;
        // fail inside the first successor lookup, after initial registration
        if count == 2 {
            panic_any(73u16);
        }
        fixture::fixed(0)
    })
    .unwrap();
    let result = catch_unwind(AssertUnwindSafe(|| model.poll(clock(60_000, 60_000))));
    let panic = result.unwrap_err();
    assert_eq!(panic.downcast_ref::<u16>(), Some(&73));
    assert_eq!(model.alarm(), Err(Hold::Interrupted));
    assert_eq!(model.poll(clock(120_000, 120_000)), Err(Hold::Interrupted));
}

// expire the whole model rather than reorder elapsed samples
#[test]
fn invalid_clock_order_is_a_sticky_queue_hold() {
    let registrations = [minute(Zone::Process)];
    let mut model =
        SchedulerModel::new(&registrations, clock(-100, 40), |_, _| fixture::fixed(0)).unwrap();
    let fault = Hold::Queue(QueueHold::NonMonotonicSample);
    assert_eq!(model.poll(clock(-90, 39)), Err(fault));
    assert_eq!(model.alarm(), Err(fault));
    assert_eq!(model.poll(clock(900, 1_040)), Err(fault));
}

#[derive(Clone, Copy)]
enum ClockAction {
    Advance(u64),
    Jump(i64),
}

type Fire<'a> = (&'a str, i64, i64, u64);

struct Case<'a> {
    name: &'a str,
    process_is_pacific: bool,
    initial: ClockSample,
    ids: Vec<&'a str>,
    actions: Vec<ClockAction>,
    observed: Vec<Fire<'a>>,
}

// read the existing exact canonical rule fixture without taking next occurrences
fn rules() -> BTreeMap<&'static str, Registration> {
    let mut rows = BTreeMap::new();
    // use rule inputs only, never the sibling fixture's calculated results
    for line in include_str!("scheduler_calendar_span_vectors.tsv").lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        // retain each inventoried registration under its opaque exact ID
        if let ["rule", id, zone, hour, minutes, seconds] = fields.as_slice() {
            let zone = match *zone {
                "process" => Zone::Process,
                "Pacific" => Zone::Pacific,
                _ => panic!("unknown rule zone"),
            };
            let hour = (*hour != "*").then(|| hour.parse().unwrap());
            let rule = Rule::new(
                hour,
                fixture::minute_mask(minutes),
                seconds.parse().unwrap(),
            )
            .unwrap();
            assert!(rows.insert(*id, Registration { rule, zone }).is_none());
        }
    }
    assert_eq!(rows.len(), 21);
    rows
}

// apply elapsed input to the wall clock without allowing it to run backwards
fn advance_to(sample: &mut ClockSample, elapsed_ms: u64) {
    let delay = elapsed_ms.checked_sub(sample.elapsed_ms).unwrap();
    sample.wall_ms += i64::try_from(delay).unwrap();
    sample.elapsed_ms = elapsed_ms;
}

// calculate a full event trace without using the node outputs
fn replay<'a>(case: &Case<'a>, rules: &BTreeMap<&str, Registration>) -> Vec<Fire<'a>> {
    let registrations = case.ids.iter().map(|id| rules[id]).collect::<Vec<_>>();
    let mut sample = case.initial;
    let mut model = SchedulerModel::new(&registrations, sample, |zone, second| match zone {
        Zone::Process if !case.process_is_pacific => fixture::fixed(0),
        Zone::Process | Zone::Pacific => fixture::pacific(second),
    })
    .unwrap();
    let mut fired = Vec::new();
    let mut wakes = 0;
    // wall jumps update only civil time, with no wake generated by the jump
    for action in &case.actions {
        match *action {
            ClockAction::Jump(delta) => sample.wall_ms += delta,
            ClockAction::Advance(delta) => {
                let finish = sample.elapsed_ms.checked_add(delta).unwrap();
                // drive only the elapsed deadlines reached by this advance
                while let Some(wake) = model.alarm().unwrap().filter(|&wake| wake <= finish) {
                    wakes += 1;
                    assert!(wakes <= 256, "{} has excess timer wakes", case.name);
                    advance_to(&mut sample, wake);
                    // report the modeled slot only after scheduling succeeds
                    if let Some(slot) = model.poll(sample).unwrap() {
                        fired.push((
                            case.ids[slot.registration],
                            slot.wall_ms,
                            sample.wall_ms,
                            sample.elapsed_ms,
                        ));
                    }
                }
                advance_to(&mut sample, finish);
            }
        }
    }
    fired
}

// decode full cases and require exact node output without a circular input
#[test]
fn combined_calendar_and_queue_match_pinned_node_trace() {
    let rules = rules();
    let mut current: Option<Case<'_>> = None;
    let mut covered_rules = BTreeSet::new();
    let mut covered_cases = BTreeSet::new();
    // consume the exact fixture vocabulary
    for line in include_str!("scheduler_model_vectors.tsv").lines() {
        match line.split('\t').collect::<Vec<_>>().as_slice() {
            ["schema", "ferry-p3-scheduler-clock-composition-v1"] => {}
            ["case", name, zone @ ("UTC" | "Pacific"), wall, elapsed] => {
                assert!(current.is_none());
                assert!(covered_cases.insert(*name));
                current = Some(Case {
                    name,
                    process_is_pacific: *zone == "Pacific",
                    initial: clock(wall.parse().unwrap(), elapsed.parse().unwrap()),
                    ids: Vec::new(),
                    actions: Vec::new(),
                    observed: Vec::new(),
                });
            }
            ["register", id] => {
                let case = current.as_mut().unwrap();
                assert!(case.actions.is_empty() && !case.ids.contains(id));
                assert!(rules.contains_key(id));
                case.ids.push(id);
                covered_rules.insert(*id);
            }
            ["jump", delta] => current
                .as_mut()
                .unwrap()
                .actions
                .push(ClockAction::Jump(delta.parse().unwrap())),
            ["advance", delta] => current
                .as_mut()
                .unwrap()
                .actions
                .push(ClockAction::Advance(delta.parse().unwrap())),
            ["fire", id, scheduled, actual, elapsed] => current.as_mut().unwrap().observed.push((
                id,
                scheduled.parse().unwrap(),
                actual.parse().unwrap(),
                elapsed.parse().unwrap(),
            )),
            ["end", name] => {
                let case = current.take().unwrap();
                assert_eq!(case.name, *name);
                assert!(!case.ids.is_empty() && !case.observed.is_empty());
                assert_eq!(replay(&case, &rules), case.observed, "{}", case.name);
            }
            _ => panic!("unknown fixture row: {line}"),
        }
    }
    assert!(current.is_none());
    assert!(covered_cases.len() >= 4);
    assert_eq!(covered_rules.len(), rules.len());
}
