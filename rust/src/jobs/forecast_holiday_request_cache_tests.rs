use super::*;

use std::{cell::Cell, rc::Rc};

/// Construct one checked fixture date without hiding invalid data.
fn date(year: i32, month: u8, day: u8) -> ForecastLocalDate {
    ForecastLocalDate::new(year, month, day).expect("fixture date")
}

#[derive(Clone)]
struct Handle {
    dropped: Rc<Cell<usize>>,
    id: u8,
}

impl Drop for Handle {
    /// Prove a settled request no longer retains its effect handle.
    fn drop(&mut self) {
        self.dropped.set(self.dropped.get() + 1);
    }
}

/// Cache hits and in-flight callers share settlement while starting only one handle.
#[test]
fn pending_join_and_successful_cache_hit_share_one_settlement() {
    let starts = Cell::new(0);
    let dropped = Rc::new(Cell::new(0));
    let year = ForecastHolidayYear::Calendar(2026);
    let mut cache = ForecastHolidayRequestCache::default();
    let first = cache.get_or_start(year, || {
        starts.set(starts.get() + 1);
        Handle {
            dropped: dropped.clone(),
            id: 1,
        }
    });
    let joined = cache.get_or_start(year, || panic!("joined request started twice"));
    assert_eq!(cache.pending_handle(&joined).unwrap().unwrap().id, 1);
    assert!(first.dates().is_none());
    cache
        .finish(&first, Some([date(2026, 7, 4)].into_iter().collect()))
        .unwrap();
    assert_eq!(starts.get(), 1);
    assert_eq!(dropped.get(), 1);
    assert_eq!(
        joined.dates().unwrap(),
        &[date(2026, 7, 4)].into_iter().collect()
    );
    let cached = cache.get_or_start(year, || panic!("cached year started again"));
    assert_eq!(cached.dates(), first.dates());
    assert!(cache.pending_handle(&cached).unwrap().is_none());
}

/// A source provider failure settles current listeners empty but permits immediate retry.
#[test]
fn failure_settles_joiners_and_retry_uses_a_new_generation() {
    let dropped = Rc::new(Cell::new(0));
    let year = ForecastHolidayYear::Calendar(2027);
    let mut cache = ForecastHolidayRequestCache::default();
    let failed = cache.get_or_start(year, || Handle {
        dropped: dropped.clone(),
        id: 1,
    });
    let joined = failed.clone();
    cache.finish(&failed, None).unwrap();
    assert_eq!(joined.dates(), Some(&BTreeSet::new()));
    assert_eq!(dropped.get(), 1);
    assert!(matches!(
        cache.pending_handle(&failed),
        Err(ForecastHolidayCacheError::StaleTicket)
    ));
    let retry = cache.get_or_start(year, || Handle {
        dropped: dropped.clone(),
        id: 2,
    });
    assert_eq!(cache.pending_handle(&retry).unwrap().unwrap().id, 2);
    assert_eq!(
        cache.finish(&failed, Some(BTreeSet::new())),
        Err(ForecastHolidayCacheError::StaleTicket)
    );
    cache.finish(&retry, Some(BTreeSet::new())).unwrap();
    assert_eq!(dropped.get(), 2);
    assert_eq!(retry.dates(), Some(&BTreeSet::new()));
}

/// Independent years may settle out of order without changing their tickets.
#[test]
fn years_settle_out_of_order() {
    let dropped = Rc::new(Cell::new(0));
    let mut cache = ForecastHolidayRequestCache::default();
    let first = cache.get_or_start(ForecastHolidayYear::Calendar(2024), || Handle {
        dropped: dropped.clone(),
        id: 1,
    });
    let second = cache.get_or_start(ForecastHolidayYear::Calendar(2025), || Handle {
        dropped: dropped.clone(),
        id: 2,
    });
    cache
        .finish(&second, Some([date(2025, 1, 1)].into_iter().collect()))
        .unwrap();
    assert!(first.dates().is_none());
    cache
        .finish(&first, Some([date(2024, 1, 1)].into_iter().collect()))
        .unwrap();
    assert_eq!(dropped.get(), 2);
    assert!(first.dates().unwrap().contains(&date(2024, 1, 1)));
    assert!(second.dates().unwrap().contains(&date(2025, 1, 1)));
}

/// Foreign tickets and duplicate successful settlement fail closed.
#[test]
fn foreign_and_duplicate_tickets_are_rejected() {
    let mut left = ForecastHolidayRequestCache::default();
    let mut right: ForecastHolidayRequestCache<()> = ForecastHolidayRequestCache::default();
    let ticket = left.get_or_start(ForecastHolidayYear::Invalid, || ());
    assert_eq!(
        right.pending_handle(&ticket),
        Err(ForecastHolidayCacheError::ForeignCache)
    );
    assert_eq!(
        right.finish(&ticket, Some(BTreeSet::new())),
        Err(ForecastHolidayCacheError::ForeignCache)
    );
    left.finish(&ticket, Some(BTreeSet::new())).unwrap();
    assert_eq!(
        left.finish(&ticket, Some(BTreeSet::new())),
        Err(ForecastHolidayCacheError::DuplicateSettlement)
    );
}

/// Emit the source request/cache lifecycle without relying on an async runtime.
#[test]
fn source_cache_protocol() {
    println!("forecast holiday request cache oracle begin");
    let starts = Cell::new(0_u8);
    let mut cache = ForecastHolidayRequestCache::default();
    let year = ForecastHolidayYear::Calendar(2026);
    let first = cache.get_or_start(year, || {
        starts.set(starts.get() + 1);
        starts.get()
    });
    let joined = cache.get_or_start(year, || panic!("join started twice"));
    println!(
        "join;{};{}",
        starts.get(),
        first.dates().is_none() && joined.dates().is_none()
    );
    cache
        .finish(&first, Some([date(2026, 7, 4)].into_iter().collect()))
        .unwrap();
    println!(
        "success;{};{};{}",
        starts.get(),
        first.dates().unwrap().len(),
        joined.dates().unwrap().len()
    );
    let cached = cache.get_or_start(year, || panic!("cache started again"));
    println!("cache;{};{}", starts.get(), cached.dates().unwrap().len());

    let starts = Cell::new(0_u8);
    let mut failed_cache = ForecastHolidayRequestCache::default();
    let failed = failed_cache.get_or_start(ForecastHolidayYear::Calendar(2027), || {
        starts.set(starts.get() + 1);
        starts.get()
    });
    let failed_join = failed_cache.get_or_start(ForecastHolidayYear::Calendar(2027), || {
        panic!("failure join started twice")
    });
    failed_cache.finish(&failed, None).unwrap();
    let retry = failed_cache.get_or_start(ForecastHolidayYear::Calendar(2027), || {
        starts.set(starts.get() + 1);
        starts.get()
    });
    println!(
        "failure;{};{};{}",
        starts.get(),
        failed_join.dates().unwrap().len(),
        failed_cache
            .pending_handle(&retry)
            .unwrap()
            .copied()
            .unwrap()
    );

    let mut ordered = ForecastHolidayRequestCache::default();
    let earlier = ordered.get_or_start(ForecastHolidayYear::Calendar(2028), || 1_u8);
    let later = ordered.get_or_start(ForecastHolidayYear::Calendar(2029), || 2_u8);
    ordered
        .finish(&later, Some([date(2029, 1, 1)].into_iter().collect()))
        .unwrap();
    println!(
        "out-of-order;{};{}",
        earlier.dates().is_none(),
        later.dates().unwrap().len()
    );
    ordered
        .finish(&earlier, Some([date(2028, 1, 1)].into_iter().collect()))
        .unwrap();

    let starts = Cell::new(0_u8);
    let mut invalid_cache = ForecastHolidayRequestCache::default();
    let invalid = invalid_cache.get_or_start(ForecastHolidayYear::Invalid, || {
        starts.set(starts.get() + 1);
        starts.get()
    });
    let invalid_join =
        invalid_cache.get_or_start(ForecastHolidayYear::Invalid, || panic!("invalid join"));
    println!(
        "invalid-join;{};{}",
        starts.get(),
        invalid.dates().is_none() && invalid_join.dates().is_none()
    );
    println!("forecast holiday request cache oracle end");
}
