mod document_cache;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use document_cache::{
    CacheFailure, CacheKeyError, CacheOutcome, CacheSizes, CandidateValidation, DocumentCache,
    DocumentCacheKey, DocumentCacheOptions, DocumentCacheRequest, DocumentKind, HostProfile,
};

/// Builds the canonical static About document identity.
fn static_key(path: &str) -> DocumentCacheKey {
    DocumentCacheKey {
        ad_fingerprint: None,
        canonical_path: path.to_owned(),
        host_profile: HostProfile::FerryFyi,
        kind: DocumentKind::Static,
        normalized_query: String::new(),
        refresh_window_id: None,
    }
}

/// Builds one fixed-window dynamic identity with an optional ad fingerprint.
fn dynamic_key(window: &str, fingerprint: Option<&str>) -> DocumentCacheKey {
    DocumentCacheKey {
        ad_fingerprint: fingerprint.map(str::to_owned),
        canonical_path: "/today".to_owned(),
        host_profile: HostProfile::FerryFyi,
        kind: DocumentKind::Dynamic,
        normalized_query: String::new(),
        refresh_window_id: Some(window.to_owned()),
    }
}

/// Builds an enabled request with persistence enabled.
fn request(key: &DocumentCacheKey) -> DocumentCacheRequest<'_> {
    DocumentCacheRequest {
        cache_enabled: true,
        enabled: true,
        key,
    }
}

/// Extracts a shared string document for concise parity assertions.
fn document(result: &document_cache::DocumentCacheResult<String>) -> Option<&str> {
    result.document.as_deref().map(String::as_str)
}

/// Waits until all intended coalesced callers are attached to one fill.
fn wait_for_waiters(cache: &DocumentCache<String>, key: &DocumentCacheKey, expected: usize) {
    let deadline = Instant::now() + Duration::from_secs(1);
    // bounded polling makes the handoff assertion independent of scheduling
    loop {
        let observed = cache.waiter_count_for_test(key).expect("valid waiter key");
        // return only when every intended waiter is blocked on the shared result
        if observed == expected {
            return;
        }
        assert!(Instant::now() < deadline, "waiter did not attach");
        thread::sleep(Duration::from_millis(1));
    }
}

// preserve key separation and hit behavior across route identity fields
#[test]
fn separates_static_dynamic_host_and_query_identities() {
    let cache = DocumentCache::default();
    let static_about = static_key("/about");
    let dynamic_today = dynamic_key("2026-07-28T03:00", None);
    let mut host = static_key("/about");
    host.host_profile = HostProfile::HowManyBoatsToday;
    let mut query = static_key("/about");
    query.normalized_query = "date=2026-07-28".to_owned();
    for (key, value) in [
        (&static_about, "static"),
        (&dynamic_today, "dynamic"),
        (&host, "host"),
        (&query, "query"),
    ] {
        let result = cache
            .get_or_create(request(key), || Ok(value.to_owned()), None)
            .expect("valid key");
        assert_eq!(result.outcome, CacheOutcome::Miss);
    }
    let hit = cache
        .get_or_create(request(&static_about), || Ok("wrong".to_owned()), None)
        .expect("static hit");
    assert_eq!(document(&hit), Some("static"));
    assert_eq!(hit.outcome, CacheOutcome::Hit);
    assert_eq!(
        cache.sizes(),
        CacheSizes {
            dynamic: 1,
            in_flight: 0,
            static_entries: 3,
        }
    );
}

// coalesce identical work and hide loader failures from every caller
#[test]
fn coalesces_identical_fills_and_retries_after_failure() {
    let cache = Arc::new(DocumentCache::default());
    let key = static_key("/about");
    let (started_sender, started_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::channel();
    let owner_cache = Arc::clone(&cache);
    let owner_key = key.clone();
    let owner = thread::spawn(move || {
        owner_cache
            .get_or_create(
                request(&owner_key),
                || {
                    started_sender.send(()).expect("signal owner start");
                    release_receiver.recv().expect("release owner");
                    Ok("ready".to_owned())
                },
                None,
            )
            .expect("owner result")
    });
    started_receiver.recv().expect("owner started");
    let waiter_cache = Arc::clone(&cache);
    let waiter_key = key.clone();
    let waiter = thread::spawn(move || {
        waiter_cache
            .get_or_create(
                request(&waiter_key),
                || panic!("waiter loader must not run"),
                None,
            )
            .expect("waiter result")
    });
    thread::sleep(Duration::from_millis(20));
    release_sender.send(()).expect("release owner");
    let owner = owner.join().expect("join owner");
    let waiter = waiter.join().expect("join waiter");
    assert_eq!(owner.outcome, CacheOutcome::Miss);
    assert_eq!(waiter.outcome, CacheOutcome::Coalesced);
    assert_eq!(document(&owner), Some("ready"));
    assert_eq!(document(&waiter), Some("ready"));

    let failure_key = static_key("/failure");
    let failed = cache
        .get_or_create(request(&failure_key), || Err(()), None)
        .expect("load failure result");
    assert_eq!(failed.failure, Some(CacheFailure::Load));
    let retry = cache
        .get_or_create(request(&failure_key), || Ok("retry".to_owned()), None)
        .expect("retry result");
    assert_eq!(document(&retry), Some("retry"));
    assert_eq!(retry.outcome, CacheOutcome::Miss);
}

// retain in-flight sharing while persistence is disabled and skip all disabled work
#[test]
fn bypasses_persistence_but_still_coalesces() {
    let cache = Arc::new(DocumentCache::default());
    let key = static_key("/about");
    let bypass_request = DocumentCacheRequest {
        cache_enabled: false,
        enabled: true,
        key: &key,
    };
    let (started_sender, started_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::channel();
    let owner_cache = Arc::clone(&cache);
    let owner_key = key.clone();
    let owner = thread::spawn(move || {
        let request = DocumentCacheRequest {
            cache_enabled: false,
            enabled: true,
            key: &owner_key,
        };
        owner_cache
            .get_or_create(
                request,
                || {
                    started_sender.send(()).expect("signal owner start");
                    release_receiver.recv().expect("release owner");
                    Ok("temporary".to_owned())
                },
                None,
            )
            .expect("owner result")
    });
    started_receiver.recv().expect("owner started");
    let waiter_cache = Arc::clone(&cache);
    let waiter_key = key.clone();
    let waiter = thread::spawn(move || {
        let request = DocumentCacheRequest {
            cache_enabled: false,
            enabled: true,
            key: &waiter_key,
        };
        waiter_cache
            .get_or_create(request, || panic!("waiter loader must not run"), None)
            .expect("waiter result")
    });
    thread::sleep(Duration::from_millis(20));
    release_sender.send(()).expect("release owner");
    assert_eq!(
        owner.join().expect("join owner").outcome,
        CacheOutcome::CacheBypassed
    );
    assert_eq!(
        waiter.join().expect("join waiter").outcome,
        CacheOutcome::Coalesced
    );
    assert_eq!(cache.sizes().static_entries, 0);

    let called = AtomicBool::new(false);
    let disabled = DocumentCacheRequest {
        cache_enabled: bypass_request.cache_enabled,
        enabled: false,
        key: &DocumentCacheKey {
            canonical_path: "invalid".to_owned(),
            ..key
        },
    };
    let result = cache
        .get_or_create(
            disabled,
            || {
                called.store(true, Ordering::SeqCst);
                Ok("never".to_owned())
            },
            None,
        )
        .expect("disabled bypass precedes key validation");
    assert_eq!(result.outcome, CacheOutcome::CacheBypassed);
    assert!(!called.load(Ordering::SeqCst));
}

// atomically hand a cache-disabled terminal result to waiter then retry owner
#[test]
fn cache_disabled_success_hands_off_before_immediate_retry() {
    let cache = Arc::new(DocumentCache::default());
    let key = static_key("/cache-disabled-handoff");
    let (started_sender, started_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::channel();
    let owner_cache = Arc::clone(&cache);
    let owner_key = key.clone();
    let owner = thread::spawn(move || {
        owner_cache
            .get_or_create(
                DocumentCacheRequest {
                    cache_enabled: false,
                    enabled: true,
                    key: &owner_key,
                },
                || {
                    started_sender.send(()).expect("signal disabled owner");
                    release_receiver.recv().expect("release disabled owner");
                    Ok("temporary".to_owned())
                },
                None,
            )
            .expect("disabled owner result")
    });
    started_receiver.recv().expect("disabled owner started");
    let waiter_cache = Arc::clone(&cache);
    let waiter_key = key.clone();
    let waiter = thread::spawn(move || {
        let request = DocumentCacheRequest {
            cache_enabled: false,
            enabled: true,
            key: &waiter_key,
        };
        let shared = waiter_cache
            .get_or_create(
                request,
                || panic!("disabled waiter loader must not run"),
                None,
            )
            .expect("disabled waiter result");
        let retry = waiter_cache
            .get_or_create(request, || Ok("retry".to_owned()), None)
            .expect("immediate disabled retry");
        (shared, retry)
    });
    wait_for_waiters(&cache, &key, 1);
    release_sender.send(()).expect("release disabled owner");
    let owner = owner.join().expect("join disabled owner");
    let (shared, retry) = waiter.join().expect("join disabled waiter");
    assert_eq!(owner.outcome, CacheOutcome::CacheBypassed);
    assert_eq!(shared.outcome, CacheOutcome::Coalesced);
    assert_eq!(document(&shared), Some("temporary"));
    assert_eq!(retry.outcome, CacheOutcome::CacheBypassed);
    assert_eq!(document(&retry), Some("retry"));
    assert_eq!(cache.sizes().in_flight, 0);
    assert_eq!(cache.sizes().static_entries, 0);
}

// cap unique active work while still permitting same-key coalescing
#[test]
fn bounds_unique_in_flight_work() {
    let cache = Arc::new(DocumentCache::new(DocumentCacheOptions {
        max_dynamic_entries: None,
        max_in_flight: Some(1),
        max_static_entries: None,
    }));
    let first_key = static_key("/about");
    let (started_sender, started_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::channel();
    let owner_cache = Arc::clone(&cache);
    let owner = thread::spawn(move || {
        owner_cache
            .get_or_create(
                request(&first_key),
                || {
                    started_sender.send(()).expect("signal owner start");
                    release_receiver.recv().expect("release owner");
                    Ok("first".to_owned())
                },
                None,
            )
            .expect("owner result")
    });
    started_receiver.recv().expect("owner started");
    let overflow_called = AtomicBool::new(false);
    let overflow_key = static_key("/fares");
    let overflow = cache
        .get_or_create(
            request(&overflow_key),
            || {
                overflow_called.store(true, Ordering::SeqCst);
                Ok("overflow".to_owned())
            },
            None,
        )
        .expect("capacity result");
    assert_eq!(overflow.failure, Some(CacheFailure::Capacity));
    assert!(!overflow_called.load(Ordering::SeqCst));
    release_sender.send(()).expect("release owner");
    owner.join().expect("join owner");
}

// block rejected candidates and fills that cross a session generation
#[test]
fn blocks_noncommitting_and_old_session_candidates() {
    let cache = Arc::new(DocumentCache::default());
    let dynamic = dynamic_key("2026-07-28T03:00", None);
    let no_commit = |_document: Option<&String>| {
        Ok(CandidateValidation::ValidatedCandidate { may_commit: false })
    };
    let first = cache
        .get_or_create(
            request(&dynamic),
            || Ok("crossed".to_owned()),
            Some(&no_commit),
        )
        .expect("noncommitting result");
    assert_eq!(document(&first), Some("crossed"));
    assert_eq!(cache.sizes().dynamic, 0);

    let key = static_key("/about");
    let (started_sender, started_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::channel();
    let owner_cache = Arc::clone(&cache);
    let owner_key = key.clone();
    let owner = thread::spawn(move || {
        owner_cache
            .get_or_create(
                request(&owner_key),
                || {
                    started_sender.send(()).expect("signal old owner");
                    release_receiver.recv().expect("release old owner");
                    Ok("old".to_owned())
                },
                None,
            )
            .expect("old owner result")
    });
    started_receiver.recv().expect("old owner started");
    cache.begin_session();
    release_sender.send(()).expect("release old owner");
    let old = owner.join().expect("join old owner");
    assert_eq!(document(&old), Some("old"));
    assert_eq!(cache.sizes().static_entries, 0);
}

// keep a new session's same-key work independent from an old owner cleanup
#[test]
fn new_session_does_not_join_or_remove_old_same_key_fill() {
    let cache = Arc::new(DocumentCache::default());
    let key = static_key("/about");
    let (old_started_sender, old_started_receiver) = mpsc::channel();
    let (old_release_sender, old_release_receiver) = mpsc::channel();
    let old_cache = Arc::clone(&cache);
    let old_key = key.clone();
    let old = thread::spawn(move || {
        old_cache
            .get_or_create(
                request(&old_key),
                || {
                    old_started_sender.send(()).expect("signal old start");
                    old_release_receiver.recv().expect("release old");
                    Ok("old".to_owned())
                },
                None,
            )
            .expect("old result")
    });
    old_started_receiver.recv().expect("old started");
    cache.begin_session();

    let (new_started_sender, new_started_receiver) = mpsc::channel();
    let (new_release_sender, new_release_receiver) = mpsc::channel();
    let new_cache = Arc::clone(&cache);
    let new_key = key.clone();
    let fresh = thread::spawn(move || {
        new_cache
            .get_or_create(
                request(&new_key),
                || {
                    new_started_sender.send(()).expect("signal new start");
                    new_release_receiver.recv().expect("release new");
                    Ok("new".to_owned())
                },
                None,
            )
            .expect("new result")
    });
    new_started_receiver.recv().expect("new started");
    old_release_sender.send(()).expect("release old");
    assert_eq!(document(&old.join().expect("join old")), Some("old"));
    assert_eq!(cache.sizes().in_flight, 1);
    new_release_sender.send(()).expect("release new");
    assert_eq!(document(&fresh.join().expect("join new")), Some("new"));
    let hit = cache
        .get_or_create(request(&key), || Ok("wrong".to_owned()), None)
        .expect("new hit");
    assert_eq!(document(&hit), Some("new"));
    assert_eq!(hit.outcome, CacheOutcome::Hit);
}

// prune old windows, replace same-route variants, and preserve unrelated routes
#[test]
fn prunes_dynamic_variants_and_bounds_fifo_partitions() {
    let cache = DocumentCache::new(DocumentCacheOptions {
        max_dynamic_entries: Some(2),
        max_in_flight: Some(1),
        max_static_entries: Some(1),
    });
    let old = dynamic_key("2026-07-27T15:00", Some("old"));
    cache
        .get_or_create(request(&old), || Ok("old".to_owned()), None)
        .expect("old dynamic");
    let home_a = dynamic_key("2026-07-28T03:00", Some("home-A"));
    cache
        .get_or_create(request(&home_a), || Ok("home-A".to_owned()), None)
        .expect("home A");
    let mut fare = dynamic_key("2026-07-28T03:00", Some("fare-X"));
    fare.canonical_path = "/clinton/fare".to_owned();
    cache
        .get_or_create(request(&fare), || Ok("fare-X".to_owned()), None)
        .expect("fare X");
    let home_b = dynamic_key("2026-07-28T03:00", Some("home-B"));
    cache
        .get_or_create(request(&home_b), || Ok("home-B".to_owned()), None)
        .expect("home B");
    let fare_hit = cache
        .get_or_create(request(&fare), || Ok("wrong".to_owned()), None)
        .expect("fare hit");
    assert_eq!(document(&fare_hit), Some("fare-X"));
    cache
        .prune_dynamic(&home_b)
        .expect("prune current dynamic identity");
    assert_eq!(cache.sizes().dynamic, 2);

    let about = static_key("/about");
    let privacy = static_key("/privacy");
    cache
        .get_or_create(request(&about), || Ok("about".to_owned()), None)
        .expect("about");
    cache
        .get_or_create(request(&privacy), || Ok("privacy".to_owned()), None)
        .expect("privacy");
    assert_eq!(cache.sizes().static_entries, 1);
    let reloaded = cache
        .get_or_create(request(&about), || Ok("about-2".to_owned()), None)
        .expect("reload evicted about");
    assert_eq!(document(&reloaded), Some("about-2"));
    assert_eq!(reloaded.outcome, CacheOutcome::Miss);
    cache.invalidate();
    assert_eq!(
        cache.sizes(),
        CacheSizes {
            dynamic: 0,
            in_flight: 0,
            static_entries: 0,
        }
    );
}

// revalidate each waiter but never requery after a shared validation outage
#[test]
fn validates_waiters_and_propagates_shared_validation_failure() {
    let cache = Arc::new(DocumentCache::default());
    let key = dynamic_key("2026-07-28T03:00", None);
    let state_is_current = Arc::new(AtomicBool::new(true));
    let validation_count = Arc::new(AtomicUsize::new(0));
    let (started_sender, started_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::channel();
    let owner_cache = Arc::clone(&cache);
    let owner_key = key.clone();
    let owner_state = Arc::clone(&state_is_current);
    let owner_count = Arc::clone(&validation_count);
    let owner = thread::spawn(move || {
        let validate = move |_document: Option<&String>| {
            owner_count.fetch_add(1, Ordering::SeqCst);
            Ok(if owner_state.load(Ordering::SeqCst) {
                CandidateValidation::ValidatedCandidate { may_commit: true }
            } else {
                CandidateValidation::Invalidated
            })
        };
        owner_cache
            .get_or_create(
                request(&owner_key),
                || {
                    started_sender.send(()).expect("signal owner start");
                    release_receiver.recv().expect("release owner");
                    Ok("candidate".to_owned())
                },
                Some(&validate),
            )
            .expect("owner result")
    });
    started_receiver.recv().expect("owner started");
    let waiter_cache = Arc::clone(&cache);
    let waiter_key = key.clone();
    let waiter_state = Arc::clone(&state_is_current);
    let waiter_count = Arc::clone(&validation_count);
    let waiter = thread::spawn(move || {
        let validate = move |_document: Option<&String>| {
            waiter_count.fetch_add(1, Ordering::SeqCst);
            Ok(if waiter_state.load(Ordering::SeqCst) {
                CandidateValidation::ValidatedCandidate { may_commit: true }
            } else {
                CandidateValidation::Invalidated
            })
        };
        waiter_cache
            .get_or_create(
                request(&waiter_key),
                || panic!("waiter load must not run"),
                Some(&validate),
            )
            .expect("waiter result")
    });
    thread::sleep(Duration::from_millis(20));
    state_is_current.store(false, Ordering::SeqCst);
    release_sender.send(()).expect("release owner");
    assert_eq!(
        owner.join().expect("join owner").failure,
        Some(CacheFailure::Invalidated)
    );
    assert_eq!(
        waiter.join().expect("join waiter").failure,
        Some(CacheFailure::Invalidated)
    );
    assert_eq!(validation_count.load(Ordering::SeqCst), 2);

    let outage_key = dynamic_key("2026-07-28T15:00", None);
    let waiter_validations = Arc::new(AtomicUsize::new(0));
    let (outage_started_sender, outage_started_receiver) = mpsc::channel();
    let (outage_release_sender, outage_release_receiver) = mpsc::channel();
    let outage_cache = Arc::clone(&cache);
    let owner_key = outage_key.clone();
    let outage_owner = thread::spawn(move || {
        let validate = |_document: Option<&String>| Ok(CandidateValidation::ValidationError);
        outage_cache
            .get_or_create(
                request(&owner_key),
                || {
                    outage_started_sender.send(()).expect("signal outage owner");
                    outage_release_receiver
                        .recv()
                        .expect("release outage owner");
                    Ok("candidate".to_owned())
                },
                Some(&validate),
            )
            .expect("outage owner result")
    });
    outage_started_receiver
        .recv()
        .expect("outage owner started");
    let outage_waiter_cache = Arc::clone(&cache);
    let waiter_key = outage_key.clone();
    let waiter_counter = Arc::clone(&waiter_validations);
    let outage_waiter = thread::spawn(move || {
        let validate = move |_document: Option<&String>| {
            waiter_counter.fetch_add(1, Ordering::SeqCst);
            Ok(CandidateValidation::ValidatedCandidate { may_commit: true })
        };
        outage_waiter_cache
            .get_or_create(
                request(&waiter_key),
                || panic!("outage waiter load must not run"),
                Some(&validate),
            )
            .expect("outage waiter result")
    });
    thread::sleep(Duration::from_millis(20));
    outage_release_sender
        .send(())
        .expect("release outage owner");
    assert_eq!(
        outage_owner.join().expect("join outage owner").failure,
        Some(CacheFailure::Validation)
    );
    assert_eq!(
        outage_waiter.join().expect("join outage waiter").failure,
        Some(CacheFailure::Validation)
    );
    assert_eq!(waiter_validations.load(Ordering::SeqCst), 0);
}

// reject malformed normalized keys while preserving exact disabled bypass ordering
#[test]
fn validates_normalized_cache_keys() {
    let cache = DocumentCache::<String>::default();
    let invalid_static = static_key("about");
    assert_eq!(
        cache.get_or_create(request(&invalid_static), || Ok("x".to_owned()), None),
        Err(CacheKeyError::InvalidNormalizedKey)
    );
    let invalid_dynamic = dynamic_key("", None);
    assert_eq!(
        cache.get_or_create(request(&invalid_dynamic), || Ok("x".to_owned()), None),
        Err(CacheKeyError::InvalidNormalizedKey)
    );
}
