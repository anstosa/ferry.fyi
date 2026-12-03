use super::*;
use std::collections::BTreeMap;

// express each sampled clock separately
fn clock(wall_ms: i64, elapsed_ms: u64) -> ClockSample {
    ClockSample {
        wall_ms,
        elapsed_ms,
    }
}

// identify one registration at a civil occurrence
fn slot(registration: usize, wall_ms: i64) -> Slot {
    Slot {
        registration,
        wall_ms,
    }
}

// prefer the latest insertion among equal deadlines, including recurrences
#[test]
fn same_slot_order_depends_on_insertion_not_registration() {
    let mut queue = DispatchQueue::new();
    let now = clock(0, 0);
    queue.enqueue(now, slot(0, 10)).unwrap();
    queue.enqueue(now, slot(1, 10)).unwrap();
    queue.enqueue(now, slot(2, 20)).unwrap();
    assert_eq!(queue.alarm(), Some(10));
    assert_eq!(queue.poll(clock(9, 9)), Ok(None));
    assert_eq!(queue.poll(clock(10, 10)), Ok(Some(slot(1, 10))));
    queue.enqueue(clock(10, 10), slot(1, 20)).unwrap();
    assert_eq!(queue.alarm(), Some(11));
    assert_eq!(queue.poll(clock(10, 10)), Ok(None));
    assert_eq!(queue.poll(clock(11, 11)), Ok(Some(slot(0, 10))));
    assert_eq!(queue.poll(clock(20, 20)), Ok(Some(slot(1, 20))));
    assert_eq!(queue.poll(clock(21, 21)), Ok(Some(slot(2, 20))));
    assert_eq!(queue.alarm(), None);
}

// keep the original wake on a wall jump and retain each scheduled instant
#[test]
fn late_wake_delivers_only_one_slot_at_a_time() {
    let mut queue = DispatchQueue::new();
    let start = clock(-100, 0);
    queue.enqueue(start, slot(1, 200)).unwrap();
    queue.enqueue(start, slot(0, 0)).unwrap();
    assert_eq!(queue.poll(clock(350, 50)), Ok(None));
    assert_eq!(queue.alarm(), Some(100));
    assert_eq!(queue.poll(clock(400, 100)), Ok(Some(slot(0, 0))));
    queue.enqueue(clock(400, 100), slot(0, 100)).unwrap();
    assert_eq!(queue.poll(clock(400, 100)), Ok(None));
    assert_eq!(queue.poll(clock(401, 101)), Ok(Some(slot(0, 100))));
    assert_eq!(queue.poll(clock(402, 102)), Ok(Some(slot(1, 200))));
}

// take a fresh reading after elapsed wake and rearm if wall time is early
#[test]
fn backward_jump_cannot_dispatch_early() {
    let mut queue = DispatchQueue::new();
    queue.enqueue(clock(90, 5), slot(0, 100)).unwrap();
    assert_eq!(queue.poll(clock(50, 15)), Ok(None));
    assert_eq!(queue.alarm(), Some(65));
    queue.enqueue(clock(60, 20), slot(1, 201)).unwrap();
    assert_eq!(queue.alarm(), Some(65));
    assert_eq!(queue.poll(clock(99, 64)), Ok(None));
    assert_eq!(queue.poll(clock(100, 65)), Ok(Some(slot(0, 100))));
    assert_eq!(queue.alarm(), Some(166));
}

// restart does not import entries from a previous queue
#[test]
fn fresh_queue_only_sees_new_calendar_slots() {
    let mut queue = DispatchQueue::new();
    let now = clock(900, 90);
    assert_eq!(queue.poll(now), Ok(None));
    queue.enqueue(now, slot(4, 905)).unwrap();
    assert_eq!(queue.poll(clock(904, 94)), Ok(None));
    assert_eq!(queue.poll(clock(905, 95)), Ok(Some(slot(4, 905))));
}

// keep pending state unchanged on saturation or invalid samples
#[test]
fn admission_holds_are_atomic_and_bounded() {
    let mut queue = DispatchQueue::new();
    let now = clock(0, 10);
    // fill the full finite queue with job identities in arbitrary order
    for id in 0..SLOT_LIMIT {
        queue.enqueue(now, slot(id, 20)).unwrap();
    }
    assert_eq!(queue.alarm(), Some(30));
    assert_eq!(queue.enqueue(now, slot(0, -7)), Err(Hold::AlreadyPending));
    assert_eq!(queue.enqueue(now, slot(SLOT_LIMIT, 0)), Err(Hold::Full));
    assert_eq!(queue.poll(clock(999, 9)), Err(Hold::NonMonotonicSample));
    assert_eq!(queue.alarm(), Some(30));
    assert_eq!(
        queue.poll(clock(20, 30)),
        Ok(Some(slot(SLOT_LIMIT - 1, 20)))
    );
    assert!(queue.enqueue(clock(20, 30), slot(SLOT_LIMIT, 21)).is_ok());
}

// reject arithmetic overflow without spending the ready head
#[test]
fn elapsed_overflow_never_wraps_or_drops_work() {
    let mut queue = DispatchQueue::new();
    assert_eq!(
        queue.enqueue(clock(i64::MIN, 1), slot(0, i64::MAX)),
        Err(Hold::ElapsedOverflow)
    );
    assert_eq!(queue.alarm(), None);
    queue.enqueue(clock(0, u64::MAX - 2), slot(0, 1)).unwrap();
    queue.enqueue(clock(0, u64::MAX - 2), slot(1, 2)).unwrap();
    assert_eq!(queue.poll(clock(2, u64::MAX)), Err(Hold::ElapsedOverflow));
    assert_eq!(queue.alarm(), Some(u64::MAX - 1));
    assert_eq!(queue.pending.last(), Some(&slot(0, 1)));
}

#[derive(Clone, Copy)]
enum Action {
    Jump(i64),
    Advance(u64),
}

type Fire = (&'static str, i64, i64, u64);

struct Scenario {
    name: &'static str,
    start: ClockSample,
    registrations: Vec<(&'static str, i64)>,
    next_calendar: BTreeMap<(&'static str, i64), i64>,
    clock_changes: Vec<Action>,
    observed: Vec<Fire>,
}

// project elapsed movement onto wall time without conflating explicit jumps
fn advance_to(sample: &mut ClockSample, elapsed_ms: u64) {
    sample.wall_ms += i64::try_from(elapsed_ms.checked_sub(sample.elapsed_ms).unwrap()).unwrap();
    sample.elapsed_ms = elapsed_ms;
}

// drive the Rust queue from calendar inputs and actions, never from observed fires
fn replay(case: &Scenario) -> Vec<Fire> {
    let mut queue = DispatchQueue::new();
    let mut sample = case.start;
    let mut fired = Vec::new();
    // insert the initial calendar slots in the observed registration order
    for (id, &(_, first)) in case.registrations.iter().enumerate() {
        queue.enqueue(sample, slot(id, first)).unwrap();
    }
    // apply inputs in their original order with a finite virtual callback cap
    for action in &case.clock_changes {
        match *action {
            Action::Jump(delta) => sample.wall_ms += delta,
            Action::Advance(delta) => {
                let end = sample.elapsed_ms.checked_add(delta).unwrap();
                let mut wakes = 0;
                // drive the one chosen elapsed alarm, including wall-check rearms
                while let Some(wake) = queue.alarm().filter(|&due| due <= end) {
                    wakes += 1;
                    assert!(wakes <= 256, "{} excess timer wakes", case.name);
                    advance_to(&mut sample, wake);
                    // reschedule from the prior scheduled instant, not current wall time
                    if let Some(selected) = queue.poll(sample).unwrap() {
                        let name = case.registrations[selected.registration].0;
                        let next = case.next_calendar[&(name, selected.wall_ms)];
                        assert!(next > selected.wall_ms);
                        queue
                            .enqueue(sample, slot(selected.registration, next))
                            .unwrap();
                        fired.push((name, selected.wall_ms, sample.wall_ms, sample.elapsed_ms));
                    }
                }
                advance_to(&mut sample, end);
            }
        }
    }
    fired
}

// decode independently generated calendar inputs and observed callback traces
fn read_scenarios() -> Vec<Scenario> {
    let mut cases = Vec::new();
    let mut active: Option<Scenario> = None;
    // admit only fixed tab-separated oracle record types
    for line in include_str!("scheduler_slots_vectors.tsv").lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        match fields.as_slice() {
            ["schema", "ferry-p3-scheduler-slots-v1"] => assert!(active.is_none()),
            ["anchor", anchor] => {
                assert!(active.is_none());
                assert!(anchor.parse::<i64>().is_ok());
            }
            ["source", file, digest] => {
                assert!(active.is_none() && !file.is_empty());
                assert_eq!(digest.len(), 64);
                assert!(digest.bytes().all(|c| c.is_ascii_hexdigit()));
            }
            ["case", name, wall, elapsed] => {
                assert!(active.is_none());
                active = Some(Scenario {
                    name,
                    start: clock(wall.parse().unwrap(), elapsed.parse().unwrap()),
                    registrations: Vec::new(),
                    next_calendar: BTreeMap::new(),
                    clock_changes: Vec::new(),
                    observed: Vec::new(),
                });
            }
            ["enqueue", name, first] => {
                let case = active.as_mut().unwrap();
                assert!(!case.registrations.iter().any(|(old, _)| old == name));
                case.registrations.push((name, first.parse().unwrap()));
            }
            ["slot", name, from, to] => {
                let previous = active
                    .as_mut()
                    .unwrap()
                    .next_calendar
                    .insert((name, from.parse().unwrap()), to.parse().unwrap());
                assert_eq!(previous, None);
            }
            ["jump", delta] => active
                .as_mut()
                .unwrap()
                .clock_changes
                .push(Action::Jump(delta.parse().unwrap())),
            ["advance", delta] => active
                .as_mut()
                .unwrap()
                .clock_changes
                .push(Action::Advance(delta.parse().unwrap())),
            ["fire", name, due, wall, elapsed] => active.as_mut().unwrap().observed.push((
                name,
                due.parse().unwrap(),
                wall.parse().unwrap(),
                elapsed.parse().unwrap(),
            )),
            ["end", name] => {
                let case = active.take().unwrap();
                assert_eq!(case.name, *name);
                cases.push(case);
            }
            _ => panic!("unknown oracle row: {line}"),
        }
    }
    assert!(active.is_none());
    cases
}

// compare ordering and both clocks with the installed Node scheduler witness
#[test]
fn colliding_slots_match_node_oracle() {
    let cases = read_scenarios();
    assert_eq!(
        cases.iter().map(|case| case.name).collect::<Vec<_>>(),
        ["active-equal", "web-equal", "active-forward"]
    );
    // verify each controlled case separately to localize differences
    for case in cases {
        assert!(!case.observed.is_empty(), "{}", case.name);
        assert_eq!(replay(&case), case.observed, "{}", case.name);
    }
}
