//! Owner-only authorization after the shared application JWT boundary.

use super::application_auth::AuthorizedUser;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

const OWNER_EMAIL: &str = "anstosa@gmail.com";
const OWNER_VERIFICATION_TTL_MS: u64 = 5 * 60 * 1_000;
const OWNER_VERIFICATION_ATTEMPTS: usize = 2;

pub const OWNER_ACCESS_DENIED_BODY: &[u8] = br#"{"error":"Administrator access required"}"#;
pub const OWNER_IDENTITY_UNAVAILABLE_BODY: &[u8] =
    br#"{"error":"Administrator identity verification unavailable"}"#;

/// The bounded identity returned by Auth0 user-info for an already validated token.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnerIdentity {
    pub email: Option<String>,
    pub subject: String,
}

/// Runtime-owned Auth0 reads and the clock used by the short positive cache.
pub trait OwnerIdentityEffects {
    type Error: Send;

    /// Return the current Unix epoch in milliseconds.
    fn now_ms(&self) -> u64;

    /// Resolve identity using the validated access token's user-info endpoint.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect;

    /// Resolve the subject's email through the Management API compatibility path.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect;
}

/// The exact owner middleware outcome exposed to the HTTP adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnerRouteDecision {
    Continue,
    Respond(OwnerErrorResponse),
}

/// A transport-neutral owner middleware error response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OwnerErrorResponse {
    pub body: &'static [u8],
    pub content_type: &'static str,
    pub status: u16,
    /// The fixed public error string before the ordinary API inserts its wrapper.
    pub(crate) message: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum VerificationResult {
    Owner,
    NotOwner,
    Unavailable,
}

#[derive(Default)]
struct OwnerState {
    pending: HashMap<String, Arc<VerificationFlight>>,
    verified: HashMap<String, u64>,
}

#[derive(Default)]
struct VerificationFlight {
    state: Mutex<FlightState>,
}

#[derive(Default)]
struct FlightState {
    next_waiter_id: u64,
    result: Option<VerificationResult>,
    waiters: HashMap<u64, Waker>,
}

impl VerificationFlight {
    /// Create one cancellation-aware registration for a coalesced caller.
    fn wait(self: &Arc<Self>) -> VerificationWait {
        VerificationWait {
            flight: Arc::clone(self),
            waiter_id: None,
        }
    }

    /// Publish one terminal result and wake all coalesced callers.
    fn complete(&self, result: VerificationResult) {
        let waiters = {
            let mut state = self.state.lock().expect("owner flight state poisoned");
            // a flight has exactly one leader and one terminal result
            assert!(
                state.result.replace(result).is_none(),
                "owner flight completed twice"
            );
            std::mem::take(&mut state.waiters)
        };
        // wake outside the state lock so executors may poll immediately
        for waiter in waiters.into_values() {
            waiter.wake();
        }
    }

    /// Count retained task handles for cancellation regression tests.
    #[cfg(test)]
    fn waiter_count(&self) -> usize {
        self.state
            .lock()
            .expect("owner flight state poisoned")
            .waiters
            .len()
    }
}

struct VerificationWait {
    flight: Arc<VerificationFlight>,
    waiter_id: Option<u64>,
}

impl Future for VerificationWait {
    type Output = VerificationResult;

    /// Register or refresh exactly one waker for this live follower.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        // clone outside the flight lock because custom raw wakers own their callbacks
        let mut candidate = Some(context.waker().clone());
        let mut retired = None;
        let outcome = {
            let mut state = this
                .flight
                .state
                .lock()
                .expect("owner flight state poisoned");
            // completed flights no longer need a task registration
            if let Some(result) = state.result {
                // remove a registration left by an earlier pending poll
                if let Some(waiter_id) = this.waiter_id.take() {
                    retired = state.waiters.remove(&waiter_id);
                }
                Poll::Ready(result)
            } else if let Some(waiter_id) = this.waiter_id {
                // replace only a changed executor wake handle
                if state
                    .waiters
                    .get(&waiter_id)
                    .is_some_and(|waiter| !waiter.will_wake(context.waker()))
                {
                    retired = state.waiters.insert(
                        waiter_id,
                        candidate.take().expect("candidate waker missing"),
                    );
                }
                Poll::Pending
            } else {
                let waiter_id = state.next_waiter_id;
                state.next_waiter_id = state
                    .next_waiter_id
                    .checked_add(1)
                    .expect("owner flight waiter id exhausted");
                state.waiters.insert(
                    waiter_id,
                    candidate.take().expect("candidate waker missing"),
                );
                this.waiter_id = Some(waiter_id);
                Poll::Pending
            }
        };
        // drop unused and replaced handles outside the lock
        drop(candidate);
        drop(retired);
        outcome
    }
}

impl Drop for VerificationWait {
    /// Retire the caller's task handle when its request future is cancelled.
    fn drop(&mut self) {
        // only a pending poll can have installed a registration
        let Some(waiter_id) = self.waiter_id.take() else {
            return;
        };
        let retired = self
            .flight
            .state
            .lock()
            .expect("owner flight state poisoned")
            .waiters
            .remove(&waiter_id);
        // dropping the waker outside the lock avoids executor callbacks under it
        drop(retired);
    }
}

/// Positive owner cache plus per-subject in-flight verification registry.
#[derive(Default)]
pub struct OwnerAuthorizer {
    state: Mutex<OwnerState>,
}

impl OwnerAuthorizer {
    /// Construct an empty owner authorization cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear positive cache entries and detach current in-flight lookups.
    pub fn clear(&self) {
        let mut state = self
            .state
            .lock()
            .expect("owner authorization state poisoned");
        state.pending.clear();
        state.verified.clear();
    }

    /// Count one subject's live coalesced followers in cancellation tests.
    #[cfg(test)]
    pub(crate) fn pending_waiter_count(&self, subject: &str) -> usize {
        self.state
            .lock()
            .expect("owner authorization state poisoned")
            .pending
            .get(subject)
            .map_or(0, |flight| flight.waiter_count())
    }

    /// Select a cached result, join an existing lookup, or lead a new lookup.
    fn begin(&self, subject: &str, now_ms: u64) -> BeginVerification {
        let mut state = self
            .state
            .lock()
            .expect("owner authorization state poisoned");
        // preserve the source's strict expiry boundary and lazy eviction
        match state.verified.get(subject).copied() {
            Some(expires_at) if expires_at > now_ms => return BeginVerification::Cached,
            Some(_) => {
                state.verified.remove(subject);
            }
            None => {}
        }
        // coalesce only lookups for the same verified subject
        if let Some(flight) = state.pending.get(subject) {
            return BeginVerification::Join(Arc::clone(flight));
        }
        let flight = Arc::new(VerificationFlight::default());
        state
            .pending
            .insert(subject.to_owned(), Arc::clone(&flight));
        BeginVerification::Lead(flight)
    }

    /// Store a positive result, remove only the matching flight, and publish it.
    fn finish(
        &self,
        subject: &str,
        flight: &Arc<VerificationFlight>,
        result: VerificationResult,
        now_ms: u64,
    ) {
        {
            let mut state = self
                .state
                .lock()
                .expect("owner authorization state poisoned");
            // cache successful owner verification for exactly five minutes
            if result == VerificationResult::Owner {
                state.verified.insert(
                    subject.to_owned(),
                    now_ms.saturating_add(OWNER_VERIFICATION_TTL_MS),
                );
            }
            // avoid removing a newer flight installed after an explicit clear
            if state
                .pending
                .get(subject)
                .is_some_and(|pending| Arc::ptr_eq(pending, flight))
            {
                state.pending.remove(subject);
            }
        }
        flight.complete(result);
    }

    /// Fail closed and release coalesced callers if the leading future is cancelled.
    fn abandon(&self, subject: &str, flight: &Arc<VerificationFlight>) {
        {
            let mut state = self
                .state
                .lock()
                .expect("owner authorization state poisoned");
            // remove only the cancelled flight rather than a replacement
            if state
                .pending
                .get(subject)
                .is_some_and(|pending| Arc::ptr_eq(pending, flight))
            {
                state.pending.remove(subject);
            }
        }
        flight.complete(VerificationResult::Unavailable);
    }
}

enum BeginVerification {
    Cached,
    Join(Arc<VerificationFlight>),
    Lead(Arc<VerificationFlight>),
}

struct FlightLeader<'authorizer> {
    active: bool,
    authorizer: &'authorizer OwnerAuthorizer,
    flight: Arc<VerificationFlight>,
    subject: String,
}

impl FlightLeader<'_> {
    /// Complete the owned flight and suppress cancellation cleanup.
    fn complete(mut self, result: VerificationResult, now_ms: u64) {
        self.authorizer
            .finish(&self.subject, &self.flight, result, now_ms);
        self.active = false;
    }
}

impl Drop for FlightLeader<'_> {
    /// Release followers when an executor drops the leading request mid-lookup.
    fn drop(&mut self) {
        // normal completion already published the shared result
        if self.active {
            self.authorizer.abandon(&self.subject, &self.flight);
        }
    }
}

/// Verify one authorized user and project the exact owner middleware response.
pub async fn authorize_owner<E: OwnerIdentityEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
) -> OwnerRouteDecision {
    let flight = match authorizer.begin(user.subject(), effects.now_ms()) {
        BeginVerification::Cached => return OwnerRouteDecision::Continue,
        BeginVerification::Join(flight) => flight,
        BeginVerification::Lead(flight) => {
            let leader = FlightLeader {
                active: true,
                authorizer,
                flight: Arc::clone(&flight),
                subject: user.subject().to_owned(),
            };
            let result = verify_owner_identity(user, effects).await;
            leader.complete(result, effects.now_ms());
            flight
        }
    };
    match flight.wait().await {
        VerificationResult::Owner => OwnerRouteDecision::Continue,
        VerificationResult::NotOwner => OwnerRouteDecision::Respond(OwnerErrorResponse {
            body: OWNER_ACCESS_DENIED_BODY,
            content_type: "application/json; charset=utf-8",
            status: 403,
            message: "Administrator access required",
        }),
        VerificationResult::Unavailable => OwnerRouteDecision::Respond(OwnerErrorResponse {
            body: OWNER_IDENTITY_UNAVAILABLE_BODY,
            content_type: "application/json; charset=utf-8",
            status: 503,
            message: "Administrator identity verification unavailable",
        }),
    }
}

/// Apply user-info retry and only fall back after user-info is unavailable.
async fn verify_owner_identity<E: OwnerIdentityEffects>(
    user: &AuthorizedUser<'_>,
    effects: &E,
) -> VerificationResult {
    // validated access tokens receive two bounded user-info attempts
    if let Some(access_token) = user.access_token() {
        // retry only failures, never a successful identity mismatch
        for _ in 0..OWNER_VERIFICATION_ATTEMPTS {
            // a successful response is authoritative, including a mismatch
            if let Ok(identity) = effects.user_info(access_token).await {
                return classify_identity(user.subject(), &identity);
            }
        }
    }
    match effects.user_email(user.subject()).await {
        Ok(email) if is_owner_email(email.as_deref()) => VerificationResult::Owner,
        Ok(_) => VerificationResult::NotOwner,
        Err(_) => VerificationResult::Unavailable,
    }
}

/// Require both the validated subject and the configured owner email to match.
fn classify_identity(subject: &str, identity: &OwnerIdentity) -> VerificationResult {
    // a successful mismatch is authoritative and must not reach the fallback
    if identity.subject == subject && is_owner_email(identity.email.as_deref()) {
        VerificationResult::Owner
    } else {
        VerificationResult::NotOwner
    }
}

/// Match the source's case-insensitive comparison to its ASCII owner address.
fn is_owner_email(email: Option<&str>) -> bool {
    email.is_some_and(|candidate| candidate.eq_ignore_ascii_case(OWNER_EMAIL))
}
