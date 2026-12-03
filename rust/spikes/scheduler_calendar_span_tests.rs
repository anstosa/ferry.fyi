use super::*;
use std::collections::{BTreeMap, BTreeSet};

// the runner independently checks these exact windows against its pinned TZif
const START_2026: i64 = 1_767_225_600;
const SPRING: i64 = 1_772_964_000;
const FALL: i64 = 1_793_523_600;
const END_2026: i64 = 1_798_761_600;

// supply only known 2026 Pacific windows without guessing beyond the fixture
pub(crate) fn pacific(at: i64) -> Option<OffsetWindow> {
    let (seconds_east, until) = match at {
        START_2026..SPRING => (-28_800, SPRING),
        SPRING..FALL => (-25_200, FALL),
        FALL..END_2026 => (-28_800, END_2026),
        _ => return None,
    };
    Some(OffsetWindow {
        seconds_east,
        until_epoch_second: Some(until),
    })
}

// express a fixed offset that has no following transition
pub(crate) fn fixed(seconds_east: i32) -> Option<OffsetWindow> {
    Some(OffsetWindow {
        seconds_east,
        until_epoch_second: None,
    })
}

// clamp the strict cutoff to whole seconds on both sides of the Unix epoch
#[test]
fn strict_millisecond_boundary_and_non_minute_offset() {
    let rule = Rule::new(None, EVERY_MINUTE, 0).unwrap();
    assert_eq!(rule.next_after(-1, |_| fixed(0)), Ok(0));
    assert_eq!(rule.next_after(-60_001, |_| fixed(0)), Ok(-60_000));
    assert_eq!(rule.next_after(-60_000, |_| fixed(0)), Ok(0));
    assert_eq!(rule.next_after(0, |_| fixed(0)), Ok(60_000));
    assert_eq!(rule.next_after(29_999, |_| fixed(30)), Ok(30_000));
    assert_eq!(rule.next_after(30_000, |_| fixed(30)), Ok(90_000));
    assert_eq!(
        rule.next_after(i64::MAX, |_| fixed(0)),
        Err(Hold::TimestampRange)
    );
    let earliest = rule.next_after(i64::MIN, |_| fixed(0)).unwrap();
    assert!(earliest > i64::MIN && earliest.rem_euclid(60_000) == 0);
}

// do not choose only one UTC instant for a repeated local label
#[test]
fn fall_hour_matches_both_instants_and_spring_has_no_nonexistent_match() {
    let at_fifteen = 1 << 15;
    let fold_rule = Rule::new(Some(1), at_fifteen, 0).unwrap();
    let first = (FALL - 45 * 60) * 1_000;
    let second = (FALL + 15 * 60) * 1_000;
    assert_eq!(fold_rule.next_after(first - 1, pacific), Ok(first));
    assert_eq!(fold_rule.next_after(first, pacific), Ok(second));
    let gap_rule = Rule::new(Some(2), at_fifteen, 0).unwrap();
    assert_eq!(
        gap_rule.next_after(SPRING * 1_000 - 1, pacific),
        Ok((SPRING + 23 * 3_600 + 15 * 60) * 1_000)
    );
}

// use the new offset at the exact UTC transition
#[test]
fn transition_is_exclusive_even_when_the_old_offset_would_match() {
    let rule = Rule::new(Some(2), 1, 0).unwrap();
    assert_eq!(
        rule.next_after((SPRING - 1) * 1_000, pacific),
        Ok((SPRING + 23 * 3_600) * 1_000)
    );
    let mut looked_up = Vec::new();
    let all_minutes = Rule::new(None, EVERY_MINUTE, 0).unwrap();
    assert_eq!(
        all_minutes.next_after((SPRING - 2) * 1_000, |at| {
            looked_up.push(at);
            pacific(at)
        }),
        Ok(SPRING * 1_000)
    );
    assert_eq!(looked_up, [SPRING - 1, SPRING]);
}

// reject missing or unusable input instead of adopting an implicit zone
#[test]
fn invalid_rule_and_window_inputs_hold() {
    assert_eq!(Rule::new(None, 0, 0), Err(Hold::Rule));
    assert_eq!(Rule::new(None, 1 << 60, 0), Err(Hold::Rule));
    assert_eq!(Rule::new(Some(24), 1, 0), Err(Hold::Rule));
    assert_eq!(Rule::new(None, 1, 60), Err(Hold::Rule));
    let rule = Rule::new(Some(23), 1, 0).unwrap();
    assert_eq!(rule.next_after(0, |_| None), Err(Hold::MissingWindow));
    assert_eq!(
        rule.next_after(0, |at| Some(OffsetWindow {
            seconds_east: 0,
            until_epoch_second: Some(at)
        })),
        Err(Hold::NonAdvancingWindow)
    );
    let mut calls = 0;
    assert_eq!(
        rule.next_after(0, |at| {
            calls += 1;
            Some(OffsetWindow {
                seconds_east: 0,
                until_epoch_second: Some(at + 1),
            })
        }),
        Err(Hold::WindowLimit)
    );
    assert_eq!(calls, MAX_WINDOWS);
}

// scan individual UTC seconds as a separate slow oracle for generated rules
fn brute_force(rule: Rule, after_ms: i64, window_at: impl Fn(i64) -> i32) -> i64 {
    ((after_ms.div_euclid(1_000) + 1)..)
        .take(100_000)
        .find(|&timestamp| {
            let local = (timestamp + i64::from(window_at(timestamp))).rem_euclid(86_400);
            local % 60 == i64::from(rule.second)
                && rule.minutes & (1 << (local / 60 % 60)) != 0
                && rule
                    .hour
                    .is_none_or(|hour| i64::from(hour) == local / 3_600)
        })
        .expect("generated rules find an eligible second")
        * 1_000
}

// compare direct jumps with per-second checks near both offset changes
#[test]
fn generated_rules_match_brute_force() {
    let mut seed = 7u64;
    // generate independent minute and second marks from each seed
    for index in 0..96 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let minutes = 1 << (seed % 60) | 1 << (seed.rotate_left(17) % 60);
        let second = (seed >> 32) as u8 % 60;
        let hour = (index % 8 == 0).then_some((seed >> 16) as u8 % 24);
        let transition = if index % 2 == 0 { SPRING } else { FALL };
        let anchor = transition * 1_000 + i64::try_from(seed % 7_200_000).unwrap() - 3_600_000;
        let rule = Rule::new(hour, minutes, second).unwrap();
        assert_eq!(
            rule.next_after(anchor, pacific),
            Ok(brute_force(rule, anchor, |at| pacific(at)
                .unwrap()
                .seconds_east)),
            "generated case {index}"
        );
    }
}

// translate only the finite fixture minute grammar into the source model
pub(crate) fn minute_mask(text: &str) -> u64 {
    // a missing minute field means every minute in each eligible hour
    if text == "*" {
        return EVERY_MINUTE;
    }
    let mut mask = 0;
    // reject ambiguous masks before running the differential comparison
    for part in text.split(',') {
        let minute: u32 = part.parse().unwrap();
        assert!(minute < 60 && mask & (1 << minute) == 0);
        mask |= 1 << minute;
    }
    mask
}

// compare every recorded Node case under its independently supplied timezone
#[test]
fn matches_pinned_node_calendar_oracle() {
    let mut rules = BTreeMap::new();
    let mut counts = BTreeMap::new();
    let mut keys = BTreeSet::new();
    // tie each expected result to a distinct anchor and exact inventoried rule
    for line in include_str!("scheduler_calendar_span_vectors.tsv").lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        match fields.as_slice() {
            ["schema", "ferry-p3-scheduler-calendar-span-v1"] => assert!(rules.is_empty()),
            [
                "rule",
                id,
                zone @ ("process" | "Pacific"),
                hour,
                minutes,
                second,
            ] => {
                let hour = (*hour != "*").then(|| hour.parse().unwrap());
                let rule = Rule::new(hour, minute_mask(minutes), second.parse().unwrap()).unwrap();
                assert!(rules.insert(*id, (*zone == "Pacific", rule)).is_none());
            }
            ["next", zone @ ("UTC" | "Pacific"), id, after, expected] => {
                let after: i64 = after.parse().unwrap();
                let expected: i64 = expected.parse().unwrap();
                let (explicit_pacific, rule) = rules[id];
                assert!(expected > after && keys.insert((*zone, *id, after)));
                let in_pacific = explicit_pacific || *zone == "Pacific";
                assert_eq!(
                    rule.next_after(after, |at| {
                        // keep the fixed explicit zone separate from the process zone
                        if in_pacific { pacific(at) } else { fixed(0) }
                    }),
                    Ok(expected),
                    "{zone} {id} after {after}"
                );
                *counts.entry((*zone, *id)).or_insert(0) += 1;
            }
            _ => panic!("unrecognized calendar record: {line}"),
        }
    }
    assert_eq!(rules.len(), 21);
    assert_eq!(counts.len(), 42);
    assert!(counts.values().all(|&cases| cases >= 4));
}
