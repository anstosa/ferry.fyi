use super::*;

// require a new request without constructing a synthetic identity
fn start<V>(cache: &mut Cache<V>, now_ms: i64) -> FetchId {
    let Request::Start(id) = cache.request(now_ms).unwrap() else {
        panic!("expected transport start");
    };
    id
}

// admit the ordinary successful headers and body before publishing a parsed value
fn publish<V>(cache: &mut Cache<V>, id: FetchId, value: Arc<V>) {
    assert_eq!(cache.headers(id, Ok(200)), Ok(Step::ReadBody));
    assert_eq!(cache.body(id, Ok(())), Ok(Step::Parse));
    assert_eq!(cache.parse(id, Ok(value)), Ok(()));
}

// observe a share of the exact ready allocation
fn hit<V>(cache: &mut Cache<V>, now_ms: i64, value: &Arc<V>) {
    let Request::Hit(observed) = cache.request(now_ms).unwrap() else {
        panic!("expected cache hit");
    };
    assert!(Arc::ptr_eq(&observed, value));
}

// observe admission to the exact existing refresh
fn join<V>(cache: &mut Cache<V>, now_ms: i64, expected: FetchId) {
    let Request::Join(id) = cache.request(now_ms).unwrap() else {
        panic!("expected shared attempt");
    };
    assert_eq!(id, expected);
}

// keep empty values cached against the original wall clock and strict ttl boundary
#[test]
fn retains_empty_and_expires_from_request_start() {
    let mut cache = Cache::new(3);
    let id = start(&mut cache, 10);
    join(&mut cache, 10 + 2 * TTL_MS, id);
    let empty = Arc::new(Vec::<u8>::new());
    publish(&mut cache, id, Arc::clone(&empty));
    assert!(Arc::ptr_eq(&cache.retire(id).unwrap().unwrap(), &empty));
    hit(&mut cache, -1, &empty);
    hit(&mut cache, 10 + TTL_MS - 1, &empty);
    assert_ne!(start(&mut cache, 10 + TTL_MS), id);
}

// publish before retirement but keep an already stale result joinable
#[test]
fn models_publication_window_before_outer_retirement() {
    let mut cache = Cache::new(2);
    let old = start(&mut cache, 100);
    let value = Arc::new(7);
    publish(&mut cache, old, Arc::clone(&value));
    hit(&mut cache, 100 + TTL_MS - 1, &value);
    join(&mut cache, 100 + TTL_MS, old);
    assert!(Arc::ptr_eq(&cache.retire(old).unwrap().unwrap(), &value));
    assert_ne!(start(&mut cache, 100 + TTL_MS), old);
}

// prefer a fresh detached publication without clearing the newer join point
#[test]
fn detached_completion_can_supply_a_hit_while_newer_work_remains_active() {
    let mut cache = Cache::new(2);
    let old = start(&mut cache, 0);
    cache.reset();
    let new = start(&mut cache, 100);
    let old_value = Arc::new(1);
    publish(&mut cache, old, Arc::clone(&old_value));
    assert!(Arc::ptr_eq(
        &cache.retire(old).unwrap().unwrap(),
        &old_value
    ));
    hit(&mut cache, 300, &old_value);
    join(&mut cache, TTL_MS, new);
    let new_value = Arc::new(2);
    publish(&mut cache, new, Arc::clone(&new_value));
    assert!(Arc::ptr_eq(
        &cache.retire(new).unwrap().unwrap(),
        &new_value
    ));
    hit(&mut cache, TTL_MS + 99, &new_value);
}

// keep the observed last-completion overwrite even when it is the older attempt
#[test]
fn late_pre_reset_success_can_overwrite_a_newer_publication() {
    let mut cache = Cache::new(2);
    let old = start(&mut cache, 0);
    cache.reset();
    let new = start(&mut cache, 1000);
    let newer = Arc::new(2);
    publish(&mut cache, new, Arc::clone(&newer));
    cache.retire(new).unwrap().unwrap();
    hit(&mut cache, 1100, &newer);
    let older = Arc::new(1);
    publish(&mut cache, old, Arc::clone(&older));
    cache.retire(old).unwrap().unwrap();
    hit(&mut cache, 1200, &older);
    assert_ne!(start(&mut cache, TTL_MS), old);
}

// keep all four effect-failure categories distinct without changing the old publication
#[test]
fn failed_attempts_do_not_clear_or_refresh_an_old_value() {
    let mut cache = Cache::new(2);
    let original = start(&mut cache, 0);
    let value = Arc::new(4);
    publish(&mut cache, original, Arc::clone(&value));
    cache.retire(original).unwrap().unwrap();

    let status = start(&mut cache, TTL_MS);
    assert_eq!(cache.headers(status, Ok(304)), Ok(Step::Ready));
    assert_eq!(cache.body(status, Ok(())), Err(Error::WrongPhase));
    join(&mut cache, TTL_MS, status);
    assert_eq!(cache.retire(status), Ok(Err(Failure::Http(304))));

    let transport = start(&mut cache, TTL_MS);
    assert_eq!(cache.headers(transport, Err(())), Ok(Step::Ready));
    assert_eq!(cache.retire(transport), Ok(Err(Failure::Transport)));

    let body = start(&mut cache, TTL_MS);
    assert_eq!(cache.headers(body, Ok(204)), Ok(Step::ReadBody));
    assert_eq!(cache.body(body, Err(())), Ok(Step::Ready));
    assert_eq!(cache.retire(body), Ok(Err(Failure::Body)));

    let parse = start(&mut cache, TTL_MS);
    assert_eq!(cache.headers(parse, Ok(299)), Ok(Step::ReadBody));
    assert_eq!(cache.body(parse, Ok(())), Ok(Step::Parse));
    assert_eq!(cache.parse(parse, Err(())), Ok(()));
    assert_eq!(cache.retire(parse), Ok(Err(Failure::Parse)));

    hit(&mut cache, TTL_MS - 1, &value);
    assert_ne!(start(&mut cache, TTL_MS), parse);
}

// keep capacity and out-of-order errors local, without consuming a valid attempt
#[test]
fn local_errors_do_not_move_effect_boundaries() {
    let mut cache = Cache::new(1);
    let old = start(&mut cache, 0);
    assert_eq!(cache.retire(old), Err(Error::WrongPhase));
    assert_eq!(cache.body(old, Ok(())), Err(Error::WrongPhase));
    cache.reset();
    assert!(matches!(cache.request(1), Err(Error::PendingLimit)));
    assert_eq!(cache.headers(old, Err(())), Ok(Step::Ready));
    assert_eq!(cache.retire(old), Ok(Err(Failure::Transport)));
    assert_eq!(cache.retire(old), Err(Error::UnknownFetch));
    let next: FetchId = start::<()>(&mut cache, 2);
    assert_eq!(next.get(), old.get() + 1);
}
