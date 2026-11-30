#![allow(dead_code)]

mod document_cache;

use std::collections::HashMap;
use std::panic::set_hook;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock, mpsc};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use document_cache::{
    CacheFailure, CacheOutcome, CandidateValidation, DocumentCache, DocumentCacheKey,
    DocumentCacheOptions, DocumentCacheRequest, DocumentKind, HostProfile,
};

static INSTALL_TEST_HOOK: Once = Once::new();
static HOOK_PROBES: OnceLock<Mutex<HashMap<ThreadId, Arc<AtomicUsize>>>> = OnceLock::new();

/// Installs the host-owned counting hook before any cache callback executes.
fn install_counting_panic_hook() {
    INSTALL_TEST_HOOK.call_once(|| {
        set_hook(Box::new(|_| {
            let probes = HOOK_PROBES.get_or_init(|| Mutex::new(HashMap::new()));
            let probe = probes
                .lock()
                .expect("panic-hook probes lock poisoned")
                .get(&thread::current().id())
                .cloned();
            // count only panics explicitly armed by the current test thread
            if let Some(probe) = probe {
                probe.fetch_add(1, Ordering::SeqCst);
            }
        }));
    });
}

struct HookProbe {
    thread_id: ThreadId,
}

impl HookProbe {
    /// Arms the preexisting host hook for the current callback thread.
    fn arm(counter: Arc<AtomicUsize>) -> Self {
        let thread_id = thread::current().id();
        HOOK_PROBES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .expect("panic-hook probes lock poisoned")
            .insert(thread_id, counter);
        Self { thread_id }
    }
}

impl Drop for HookProbe {
    /// Removes only the current test thread's hook probe.
    fn drop(&mut self) {
        HOOK_PROBES
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .expect("panic-hook probes lock poisoned")
            .remove(&self.thread_id);
    }
}

/// Builds one static cache identity for panic containment cases.
fn key(path: &str) -> DocumentCacheKey {
    DocumentCacheKey {
        ad_fingerprint: None,
        canonical_path: path.to_owned(),
        host_profile: HostProfile::FerryFyi,
        kind: DocumentKind::Static,
        normalized_query: String::new(),
        refresh_window_id: None,
    }
}

/// Builds one enabled persistent cache request.
fn request(key: &DocumentCacheKey) -> DocumentCacheRequest<'_> {
    DocumentCacheRequest {
        cache_enabled: true,
        enabled: true,
        key,
    }
}

/// Waits until exactly the expected coalesced callers are attached.
fn wait_for_waiters(cache: &DocumentCache<String>, key: &DocumentCacheKey, expected: usize) {
    let deadline = Instant::now() + Duration::from_secs(1);
    // bounded polling removes scheduler timing from panic/waiter fixtures
    loop {
        let observed = cache.waiter_count_for_test(key).expect("valid waiter key");
        // return only after every intended waiter is blocked on shared work
        if observed == expected {
            return;
        }
        assert!(Instant::now() < deadline, "waiter did not attach");
        thread::sleep(Duration::from_millis(1));
    }
}

// loader panic becomes one shared load failure and releases capacity for retry
#[test]
fn loader_panic_notifies_waiter_and_releases_capacity() {
    install_counting_panic_hook();
    let cache = Arc::new(DocumentCache::new(DocumentCacheOptions {
        max_dynamic_entries: None,
        max_in_flight: Some(1),
        max_static_entries: None,
    }));
    let cache_key = key("/loader-panic");
    let (started_sender, started_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::channel();
    let owner_cache = Arc::clone(&cache);
    let owner_key = cache_key.clone();
    let owner_hook = Arc::new(AtomicUsize::new(0));
    let owner_hook_thread = Arc::clone(&owner_hook);
    let owner = thread::spawn(move || {
        let _hook_probe = HookProbe::arm(owner_hook_thread);
        owner_cache
            .get_or_create(
                request(&owner_key),
                || {
                    started_sender.send(()).expect("signal loader start");
                    release_receiver.recv().expect("release loader panic");
                    panic!("private loader panic text");
                },
                None,
            )
            .expect("owner result")
    });
    started_receiver.recv().expect("loader started");
    let waiter_cache = Arc::clone(&cache);
    let waiter_key = cache_key.clone();
    let waiter = thread::spawn(move || {
        let failure = waiter_cache
            .get_or_create(
                request(&waiter_key),
                || panic!("waiter loader must not run"),
                None,
            )
            .expect("waiter result");
        let retry = waiter_cache
            .get_or_create(request(&waiter_key), || Ok("waiter-retry".to_owned()), None)
            .expect("immediate waiter retry");
        (failure, retry)
    });
    wait_for_waiters(&cache, &cache_key, 1);
    release_sender.send(()).expect("release loader panic");
    let owner = owner.join().expect("join owner");
    let (waiter, waiter_retry) = waiter.join().expect("join waiter");
    assert_eq!(owner.failure, Some(CacheFailure::Load));
    assert_eq!(waiter.failure, Some(CacheFailure::Load));
    assert_eq!(owner.document, None);
    assert_eq!(waiter.document, None);
    assert_eq!(waiter_retry.outcome, CacheOutcome::Miss);
    assert_eq!(
        waiter_retry.document.as_deref().map(String::as_str),
        Some("waiter-retry")
    );
    assert_eq!(cache.sizes().in_flight, 0);

    let retry_key = key("/after-loader-panic");
    let retry = cache
        .get_or_create(request(&retry_key), || Ok("retry".to_owned()), None)
        .expect("capacity released for retry");
    assert_eq!(retry.outcome, CacheOutcome::Miss);
    assert_eq!(owner_hook.load(Ordering::SeqCst), 1);
}

// owner validation panic is shared as validation failure without waiter requery
#[test]
fn owner_validation_panic_notifies_waiter_without_requery() {
    install_counting_panic_hook();
    let cache = Arc::new(DocumentCache::default());
    let cache_key = key("/owner-validation-panic");
    let (started_sender, started_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::channel();
    let owner_cache = Arc::clone(&cache);
    let owner_key = cache_key.clone();
    let owner_hook = Arc::new(AtomicUsize::new(0));
    let owner_hook_thread = Arc::clone(&owner_hook);
    let owner = thread::spawn(move || {
        let _hook_probe = HookProbe::arm(owner_hook_thread);
        let validate = |_document: Option<&String>| -> Result<CandidateValidation, ()> {
            panic!("private owner validation panic text");
        };
        owner_cache
            .get_or_create(
                request(&owner_key),
                || {
                    started_sender.send(()).expect("signal validation load");
                    release_receiver.recv().expect("release validation load");
                    Ok("candidate".to_owned())
                },
                Some(&validate),
            )
            .expect("owner result")
    });
    started_receiver.recv().expect("validation load started");
    let waiter_validations = Arc::new(AtomicUsize::new(0));
    let waiter_cache = Arc::clone(&cache);
    let waiter_key = cache_key.clone();
    let waiter_count = Arc::clone(&waiter_validations);
    let waiter = thread::spawn(move || {
        let validate = move |_document: Option<&String>| {
            waiter_count.fetch_add(1, Ordering::SeqCst);
            Ok(CandidateValidation::ValidatedCandidate { may_commit: true })
        };
        waiter_cache
            .get_or_create(
                request(&waiter_key),
                || panic!("waiter loader must not run"),
                Some(&validate),
            )
            .expect("waiter result")
    });
    wait_for_waiters(&cache, &cache_key, 1);
    release_sender.send(()).expect("release validation panic");
    let owner = owner.join().expect("join owner");
    let waiter = waiter.join().expect("join waiter");
    assert_eq!(owner.failure, Some(CacheFailure::Validation));
    assert_eq!(waiter.failure, Some(CacheFailure::Validation));
    assert_eq!(waiter_validations.load(Ordering::SeqCst), 0);
    assert_eq!(cache.sizes().in_flight, 0);
    assert_eq!(owner_hook.load(Ordering::SeqCst), 1);
}

// waiter validation panic fails only that waiter while owner commits normally
#[test]
fn waiter_validation_panic_is_isolated_from_owner_and_cache() {
    install_counting_panic_hook();
    let cache = Arc::new(DocumentCache::default());
    let cache_key = key("/waiter-validation-panic");
    let (started_sender, started_receiver) = mpsc::channel();
    let (release_sender, release_receiver) = mpsc::channel();
    let owner_cache = Arc::clone(&cache);
    let owner_key = cache_key.clone();
    let owner = thread::spawn(move || {
        let validate = |_document: Option<&String>| {
            Ok(CandidateValidation::ValidatedCandidate { may_commit: true })
        };
        owner_cache
            .get_or_create(
                request(&owner_key),
                || {
                    started_sender.send(()).expect("signal owner load");
                    release_receiver.recv().expect("release owner load");
                    Ok("committed".to_owned())
                },
                Some(&validate),
            )
            .expect("owner result")
    });
    started_receiver.recv().expect("owner load started");
    let waiter_cache = Arc::clone(&cache);
    let waiter_key = cache_key.clone();
    let waiter_hook = Arc::new(AtomicUsize::new(0));
    let waiter_hook_thread = Arc::clone(&waiter_hook);
    let waiter = thread::spawn(move || {
        let _hook_probe = HookProbe::arm(waiter_hook_thread);
        let validate = |_document: Option<&String>| -> Result<CandidateValidation, ()> {
            panic!("private waiter validation panic text");
        };
        waiter_cache
            .get_or_create(
                request(&waiter_key),
                || panic!("waiter loader must not run"),
                Some(&validate),
            )
            .expect("waiter result")
    });
    wait_for_waiters(&cache, &cache_key, 1);
    release_sender.send(()).expect("release owner load");
    let owner = owner.join().expect("join owner");
    let waiter = waiter.join().expect("join waiter");
    assert_eq!(owner.outcome, CacheOutcome::Miss);
    assert_eq!(
        owner.document.as_deref().map(String::as_str),
        Some("committed")
    );
    assert_eq!(waiter.failure, Some(CacheFailure::Validation));
    assert_eq!(waiter.document, None);
    let hit = cache
        .get_or_create(
            request(&cache_key),
            || panic!("committed hit must not load"),
            None,
        )
        .expect("committed hit");
    assert_eq!(hit.outcome, CacheOutcome::Hit);
    assert_eq!(waiter_hook.load(Ordering::SeqCst), 1);
}

// old panicking owner cleanup cannot remove a new session's same-key fill
#[test]
fn old_session_panic_preserves_new_same_key_owner() {
    install_counting_panic_hook();
    let cache = Arc::new(DocumentCache::default());
    let cache_key = key("/generation-panic");
    let (old_started_sender, old_started_receiver) = mpsc::channel();
    let (old_release_sender, old_release_receiver) = mpsc::channel();
    let old_cache = Arc::clone(&cache);
    let old_key = cache_key.clone();
    let old_hook = Arc::new(AtomicUsize::new(0));
    let old_hook_thread = Arc::clone(&old_hook);
    let old_owner = thread::spawn(move || {
        let _hook_probe = HookProbe::arm(old_hook_thread);
        old_cache
            .get_or_create(
                request(&old_key),
                || {
                    old_started_sender.send(()).expect("signal old loader");
                    old_release_receiver.recv().expect("release old panic");
                    panic!("private old generation panic text");
                },
                None,
            )
            .expect("old owner result")
    });
    old_started_receiver.recv().expect("old owner started");
    let old_waiter_cache = Arc::clone(&cache);
    let old_waiter_key = cache_key.clone();
    let old_waiter = thread::spawn(move || {
        old_waiter_cache
            .get_or_create(
                request(&old_waiter_key),
                || panic!("old waiter loader must not run"),
                None,
            )
            .expect("old waiter result")
    });
    wait_for_waiters(&cache, &cache_key, 1);
    cache.begin_session();

    let (new_started_sender, new_started_receiver) = mpsc::channel();
    let (new_release_sender, new_release_receiver) = mpsc::channel();
    let new_cache = Arc::clone(&cache);
    let new_key = cache_key.clone();
    let new_owner = thread::spawn(move || {
        new_cache
            .get_or_create(
                request(&new_key),
                || {
                    new_started_sender.send(()).expect("signal new loader");
                    new_release_receiver.recv().expect("release new loader");
                    Ok("new".to_owned())
                },
                None,
            )
            .expect("new owner result")
    });
    new_started_receiver.recv().expect("new owner started");
    old_release_sender.send(()).expect("release old panic");
    assert_eq!(
        old_owner.join().expect("join old owner").failure,
        Some(CacheFailure::Load)
    );
    assert_eq!(
        old_waiter.join().expect("join old waiter").failure,
        Some(CacheFailure::Load)
    );
    assert_eq!(cache.sizes().in_flight, 1);
    new_release_sender.send(()).expect("release new loader");
    let fresh = new_owner.join().expect("join new owner");
    assert_eq!(fresh.outcome, CacheOutcome::Miss);
    assert_eq!(fresh.document.as_deref().map(String::as_str), Some("new"));
    let hit = cache
        .get_or_create(
            request(&cache_key),
            || panic!("new generation hit must not load"),
            None,
        )
        .expect("new generation hit");
    assert_eq!(hit.outcome, CacheOutcome::Hit);
    assert_eq!(old_hook.load(Ordering::SeqCst), 1);
}
