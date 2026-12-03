//! Bind the async terminal refresh to the shared endpoint-bound WSF JSON provider.

use std::future::Future;

use crate::persistence::wsf_bulletin_sql::{
    WsfBulletinMarkInactiveError, WsfBulletinSqlTransport, mark_inactive_wsf_bulletins_for_terminal,
};

use super::{
    wsf_bulletin_cache::WsfBulletinHandle,
    wsf_bulletin_terminal_adapter::{
        WsfBulletinTerminalPersistError, persist_wsf_terminal_bulletin,
    },
    wsf_job_json_async_provider::{
        WsfJobJsonAsyncBodyDelivery, WsfJobJsonAsyncBodyFailure, WsfJobJsonAsyncClient,
        WsfJobJsonAsyncHeaderDelivery, WsfJobJsonAsyncLocalFailure, WsfJobJsonAsyncSourceFailure,
        WsfJobJsonAsyncTransport,
    },
    wsf_job_json_provider::{
        WsfJobJsonBodyReceipt, WsfJobJsonCompletion, WsfJobJsonDeliveryRejection,
        WsfJobJsonEndpoint, WsfJobJsonOutcome, WsfJobJsonReceipt, WsfJobJsonStartFailure,
        WsfJobJsonValue,
    },
    wsf_json_provider::{WsfJsonStatus, WsfJsonTimeout},
    wsf_json_shape::WsfJsonShapeError,
    wsf_terminal_refresh::{WsfTerminalRefreshAsyncEffects, WsfVerboseTerminal},
};

/// Select only the two physical endpoints used by terminal refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfTerminalRefreshProviderEndpoint {
    CacheFlush,
    VerboseTerminals,
}

impl WsfTerminalRefreshProviderEndpoint {
    /// Return the common provider endpoint without accepting dynamic input.
    const fn common(self) -> WsfJobJsonEndpoint {
        match self {
            Self::CacheFlush => WsfJobJsonEndpoint::TerminalCacheFlush,
            Self::VerboseTerminals => WsfJobJsonEndpoint::VerboseTerminals,
        }
    }
}

/// Preserve valid input, typed upstream fallback, and valid-JSON shape rejection separately.
#[derive(Debug, PartialEq)]
pub enum WsfTerminalRefreshProviderOutcome<T, F> {
    Value(T),
    Unavailable { fallback: T, failure: F },
    InvalidShape(WsfJsonShapeError),
}

/// Carry one endpoint result with the shared provider status sampled after settlement.
#[derive(Debug, PartialEq)]
pub struct WsfTerminalRefreshProviderCompletion<T, F> {
    status: WsfJsonStatus,
    outcome: WsfTerminalRefreshProviderOutcome<T, F>,
}

impl<T, F> WsfTerminalRefreshProviderCompletion<T, F> {
    /// Return the shared provider status after terminal receipt delivery.
    pub const fn status(&self) -> WsfJsonStatus {
        self.status
    }

    /// Borrow the exact endpoint value, fallback evidence, or shape error.
    pub const fn outcome(&self) -> &WsfTerminalRefreshProviderOutcome<T, F> {
        &self.outcome
    }

    /// Return both terminal status and endpoint-specific outcome.
    pub fn into_parts(self) -> (WsfJsonStatus, WsfTerminalRefreshProviderOutcome<T, F>) {
        (self.status, self.outcome)
    }
}

/// Retain a common completion whose endpoint or value variant violated this facade contract.
#[derive(Debug, PartialEq)]
pub struct WsfTerminalRefreshCompletionMismatch<F> {
    expected: WsfTerminalRefreshProviderEndpoint,
    status: WsfJsonStatus,
    completion: Box<WsfJobJsonCompletion<F>>,
}

impl<F> WsfTerminalRefreshCompletionMismatch<F> {
    /// Return the endpoint this facade was settling.
    pub const fn expected(&self) -> WsfTerminalRefreshProviderEndpoint {
        self.expected
    }

    /// Return the shared provider status beside the rejected completion.
    pub const fn status(&self) -> WsfJsonStatus {
        self.status
    }

    /// Borrow the rejected endpoint-bound completion without discarding evidence.
    pub const fn completion(&self) -> &WsfJobJsonCompletion<F> {
        &self.completion
    }

    /// Return all rejected completion custody to the caller.
    pub fn into_parts(
        self,
    ) -> (
        WsfTerminalRefreshProviderEndpoint,
        WsfJsonStatus,
        Box<WsfJobJsonCompletion<F>>,
    ) {
        (self.expected, self.status, self.completion)
    }
}

/// Preserve body-stage provider failure evidence without retaining response bytes.
pub type WsfTerminalRefreshBodyFailure<E, D> = WsfJobJsonAsyncBodyFailure<E, D>;

/// Preserve the exact common-provider phase that produced a source fallback.
pub type WsfTerminalRefreshSourceFailure<E, D> = WsfJobJsonAsyncSourceFailure<E, D>;

/// Return one terminal body event from an injected no-retry transport future.
pub type WsfTerminalRefreshBodyDelivery<E> = WsfJobJsonAsyncBodyDelivery<E>;

/// Return terminal headers separately from the owned body future.
pub type WsfTerminalRefreshHeaderDelivery<E, B> = WsfJobJsonAsyncHeaderDelivery<E, B>;

/// Name definite local receipt and endpoint-contract failures.
#[derive(Debug)]
pub enum WsfTerminalRefreshProviderLocalFailure {
    Admission {
        endpoint: WsfJobJsonEndpoint,
        source: super::wsf_job_json_async_provider::WsfJobJsonAdmissionError,
    },
    Start(WsfJobJsonStartFailure),
    HeaderDelivery(WsfJobJsonDeliveryRejection<WsfJobJsonReceipt>),
    BodyDelivery(WsfJobJsonDeliveryRejection<WsfJobJsonBodyReceipt>),
    UnexpectedCompletion {
        expected: WsfTerminalRefreshProviderEndpoint,
        status: WsfJsonStatus,
        endpoint: WsfJobJsonEndpoint,
    },
}

/// Separate local lifecycle rejection from decoded job-shape rejection for the refresh actor.
#[derive(Debug)]
pub enum WsfTerminalRefreshProviderError {
    Local(WsfTerminalRefreshProviderLocalFailure),
    InvalidShape {
        endpoint: WsfTerminalRefreshProviderEndpoint,
        status: WsfJsonStatus,
        source: WsfJsonShapeError,
    },
}

/// Supply the two serial bulletin persistence operations required by terminal refresh.
pub trait WsfTerminalRefreshBulletinPersistence<B> {
    type Error;

    /// Await one active bulletin write before the next cache mutation.
    fn persist_active<'a>(
        &'a mut self,
        bulletin: &'a mut B,
        seen_at_seconds: i64,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a;

    /// Await terminal inactivation only after all active bulletin writes settle.
    fn mark_inactive<'a>(
        &'a mut self,
        terminal_id: &'a str,
        active_ids: &'a [String],
        seen_at_seconds: i64,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a;
}

/// Preserve whether active persistence or terminal cleanup rejected.
#[derive(Debug, PartialEq)]
pub enum WsfTerminalRefreshBulletinPersistenceError<E> {
    Persist(WsfBulletinTerminalPersistError<E>),
    MarkInactive(WsfBulletinMarkInactiveError<E>),
}

/// Borrow only the SQL transport; synchronous bulletin cache ownership stays independent.
pub struct WsfTerminalRefreshBulletinPersistenceAdapter<'a, S> {
    transport: &'a mut S,
}

impl<'a, S> WsfTerminalRefreshBulletinPersistenceAdapter<'a, S> {
    /// Bind the existing SQL owner without borrowing or allocating a cache.
    pub const fn new(transport: &'a mut S) -> Self {
        Self { transport }
    }
}

impl<S> WsfTerminalRefreshBulletinPersistence<WsfBulletinHandle>
    for WsfTerminalRefreshBulletinPersistenceAdapter<'_, S>
where
    S: WsfBulletinSqlTransport,
{
    type Error = WsfTerminalRefreshBulletinPersistenceError<S::Error>;

    /// Delegate active persistence through the source's post-find publication snapshot.
    async fn persist_active<'a>(
        &'a mut self,
        bulletin: &'a mut WsfBulletinHandle,
        seen_at_seconds: i64,
    ) -> Result<(), Self::Error> {
        persist_wsf_terminal_bulletin(bulletin, seen_at_seconds as f64, self.transport)
            .await
            .map(|_| ())
            .map_err(WsfTerminalRefreshBulletinPersistenceError::Persist)
    }

    /// Delegate inactive cleanup through the same SQL owner.
    async fn mark_inactive<'a>(
        &'a mut self,
        terminal_id: &'a str,
        active_ids: &'a [String],
        seen_at_seconds: i64,
    ) -> Result<(), Self::Error> {
        mark_inactive_wsf_bulletins_for_terminal(
            self.transport,
            terminal_id,
            active_ids,
            seen_at_seconds as f64,
        )
        .await
        .map_err(WsfTerminalRefreshBulletinPersistenceError::MarkInactive)
    }
}

/// Retain both provider fallbacks consumed by one actual terminal refresh.
#[derive(Debug, PartialEq)]
pub struct WsfTerminalRefreshUnavailable<F> {
    pub flush: Option<F>,
    pub verbose: Option<F>,
}

/// Borrow the shared client and one independent bulletin persistence authority.
pub struct WsfTerminalRefreshProvider<'a, 'owner, T, P, D>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    persistence: &'a mut D,
    access_code: &'a str,
    timeout: WsfJsonTimeout,
    unavailable: WsfTerminalRefreshUnavailable<WsfTerminalRefreshSourceFailure<T::Error, P::Error>>,
}

impl<'a, 'owner, T, P, D> WsfTerminalRefreshProvider<'a, 'owner, T, P, D>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    /// Bind the same shared client used by camera, vessel and route requests.
    pub const fn new(
        client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
        persistence: &'a mut D,
        access_code: &'a str,
        timeout: WsfJsonTimeout,
    ) -> Self {
        Self {
            client,
            persistence,
            access_code,
            timeout,
            unavailable: WsfTerminalRefreshUnavailable {
                flush: None,
                verbose: None,
            },
        }
    }

    /// Read the actual common status without creating a second provider actor.
    pub fn status(&self) -> WsfJsonStatus {
        self.client.status()
    }

    /// Transfer the exact source failures consumed by the refresh actor's fallback decisions.
    pub fn take_unavailable(
        &mut self,
    ) -> WsfTerminalRefreshUnavailable<WsfTerminalRefreshSourceFailure<T::Error, P::Error>> {
        WsfTerminalRefreshUnavailable {
            flush: self.unavailable.flush.take(),
            verbose: self.unavailable.verbose.take(),
        }
    }

    /// Fetch and narrow the exact terminal cache-flush completion.
    pub async fn fetch_cache_flush_completion(
        &self,
    ) -> Result<
        WsfTerminalRefreshProviderCompletion<
            f64,
            WsfTerminalRefreshSourceFailure<T::Error, P::Error>,
        >,
        WsfTerminalRefreshProviderLocalFailure,
    > {
        let completion = self
            .client
            .fetch(
                WsfTerminalRefreshProviderEndpoint::CacheFlush.common(),
                self.access_code,
                self.timeout,
            )
            .await
            .map_err(local_failure)?;
        finish_cache_flush(self.client.status(), completion).map_err(contract_failure)
    }

    /// Fetch and narrow the exact verbose-terminals completion.
    pub async fn fetch_verbose_terminals_completion(
        &self,
    ) -> Result<
        WsfTerminalRefreshProviderCompletion<
            Option<Vec<WsfVerboseTerminal>>,
            WsfTerminalRefreshSourceFailure<T::Error, P::Error>,
        >,
        WsfTerminalRefreshProviderLocalFailure,
    > {
        let completion = self
            .client
            .fetch(
                WsfTerminalRefreshProviderEndpoint::VerboseTerminals.common(),
                self.access_code,
                self.timeout,
            )
            .await
            .map_err(local_failure)?;
        finish_verbose_terminals(self.client.status(), completion).map_err(contract_failure)
    }
}

impl<B, T, P, D> WsfTerminalRefreshAsyncEffects<B> for WsfTerminalRefreshProvider<'_, '_, T, P, D>
where
    B: 'static,
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    D: WsfTerminalRefreshBulletinPersistence<B>,
{
    type ProviderError = WsfTerminalRefreshProviderError;
    type PersistenceError = D::Error;

    /// Apply source fallback while keeping invalid decoded shape a typed actor error.
    async fn fetch_cache_flush(&mut self) -> Result<f64, Self::ProviderError> {
        // each new source refresh starts with no prior fallback evidence
        self.unavailable.flush = None;
        self.unavailable.verbose = None;
        let completion = self
            .fetch_cache_flush_completion()
            .await
            .map_err(WsfTerminalRefreshProviderError::Local)?;
        let (status, outcome) = completion.into_parts();
        match outcome {
            WsfTerminalRefreshProviderOutcome::Value(value) => Ok(value),
            WsfTerminalRefreshProviderOutcome::Unavailable { fallback, failure } => {
                self.unavailable.flush = Some(failure);
                Ok(fallback)
            }
            WsfTerminalRefreshProviderOutcome::InvalidShape(source) => {
                Err(WsfTerminalRefreshProviderError::InvalidShape {
                    endpoint: WsfTerminalRefreshProviderEndpoint::CacheFlush,
                    status,
                    source,
                })
            }
        }
    }

    /// Preserve decoded null and source-unavailable fallback as the source's absent response.
    async fn fetch_verbose_terminals(
        &mut self,
    ) -> Result<Option<Vec<WsfVerboseTerminal>>, Self::ProviderError> {
        let completion = self
            .fetch_verbose_terminals_completion()
            .await
            .map_err(WsfTerminalRefreshProviderError::Local)?;
        let (status, outcome) = completion.into_parts();
        match outcome {
            WsfTerminalRefreshProviderOutcome::Value(value) => Ok(value),
            WsfTerminalRefreshProviderOutcome::Unavailable { fallback, failure } => {
                self.unavailable.verbose = Some(failure);
                Ok(fallback)
            }
            WsfTerminalRefreshProviderOutcome::InvalidShape(source) => {
                Err(WsfTerminalRefreshProviderError::InvalidShape {
                    endpoint: WsfTerminalRefreshProviderEndpoint::VerboseTerminals,
                    status,
                    source,
                })
            }
        }
    }

    /// Delegate active persistence without creating provider or SQL state.
    fn persist_active_bulletin<'a>(
        &'a mut self,
        bulletin: &'a mut B,
        seen_at_seconds: i64,
    ) -> impl Future<Output = Result<(), Self::PersistenceError>> + 'a {
        self.persistence.persist_active(bulletin, seen_at_seconds)
    }

    /// Delegate inactive cleanup through the same persistence authority.
    fn mark_inactive_bulletins<'a>(
        &'a mut self,
        terminal_id: &'a str,
        active_ids: &'a [String],
        seen_at_seconds: i64,
    ) -> impl Future<Output = Result<(), Self::PersistenceError>> + 'a {
        self.persistence
            .mark_inactive(terminal_id, active_ids, seen_at_seconds)
    }
}

/// Narrow one cache-flush completion without replacing its endpoint or fallback.
pub fn finish_cache_flush<F>(
    status: WsfJsonStatus,
    completion: WsfJobJsonCompletion<F>,
) -> Result<WsfTerminalRefreshProviderCompletion<f64, F>, WsfTerminalRefreshCompletionMismatch<F>> {
    let valid = matches!(
        (completion.endpoint(), completion.outcome()),
        (
            WsfJobJsonEndpoint::TerminalCacheFlush,
            WsfJobJsonOutcome::Value(WsfJobJsonValue::TerminalCacheFlush(_))
                | WsfJobJsonOutcome::Unavailable {
                    fallback: WsfJobJsonValue::TerminalCacheFlush(0.0),
                    ..
                }
                | WsfJobJsonOutcome::InvalidShape(_)
        )
    );
    // reject any foreign endpoint or impossible fallback before consuming evidence
    if !valid {
        return Err(WsfTerminalRefreshCompletionMismatch {
            expected: WsfTerminalRefreshProviderEndpoint::CacheFlush,
            status,
            completion: Box::new(completion),
        });
    }
    let (_, outcome) = completion.into_parts();
    let outcome = match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::TerminalCacheFlush(value)) => {
            WsfTerminalRefreshProviderOutcome::Value(value)
        }
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::TerminalCacheFlush(fallback),
            failure,
        } => WsfTerminalRefreshProviderOutcome::Unavailable { fallback, failure },
        WsfJobJsonOutcome::InvalidShape(source) => {
            WsfTerminalRefreshProviderOutcome::InvalidShape(source)
        }
        _ => unreachable!("cache-flush completion was validated before consumption"),
    };
    Ok(WsfTerminalRefreshProviderCompletion { status, outcome })
}

/// Narrow one verbose-terminal completion without replacing its endpoint or fallback.
pub fn finish_verbose_terminals<F>(
    status: WsfJsonStatus,
    completion: WsfJobJsonCompletion<F>,
) -> Result<
    WsfTerminalRefreshProviderCompletion<Option<Vec<WsfVerboseTerminal>>, F>,
    WsfTerminalRefreshCompletionMismatch<F>,
> {
    let valid = matches!(
        (completion.endpoint(), completion.outcome()),
        (
            WsfJobJsonEndpoint::VerboseTerminals,
            WsfJobJsonOutcome::Value(WsfJobJsonValue::VerboseTerminals(_))
                | WsfJobJsonOutcome::Unavailable {
                    fallback: WsfJobJsonValue::VerboseTerminals(None),
                    ..
                }
                | WsfJobJsonOutcome::InvalidShape(_)
        )
    );
    // reject any foreign endpoint or impossible fallback before consuming evidence
    if !valid {
        return Err(WsfTerminalRefreshCompletionMismatch {
            expected: WsfTerminalRefreshProviderEndpoint::VerboseTerminals,
            status,
            completion: Box::new(completion),
        });
    }
    let (_, outcome) = completion.into_parts();
    let outcome = match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::VerboseTerminals(value)) => {
            WsfTerminalRefreshProviderOutcome::Value(value)
        }
        WsfJobJsonOutcome::Unavailable {
            fallback: WsfJobJsonValue::VerboseTerminals(fallback),
            failure,
        } => WsfTerminalRefreshProviderOutcome::Unavailable { fallback, failure },
        WsfJobJsonOutcome::InvalidShape(source) => {
            WsfTerminalRefreshProviderOutcome::InvalidShape(source)
        }
        _ => unreachable!("verbose-terminal completion was validated before consumption"),
    };
    Ok(WsfTerminalRefreshProviderCompletion { status, outcome })
}

/// Preserve the common local lifecycle rejection at the terminal boundary.
fn local_failure(failure: WsfJobJsonAsyncLocalFailure) -> WsfTerminalRefreshProviderLocalFailure {
    match failure {
        WsfJobJsonAsyncLocalFailure::Admission { endpoint, source } => {
            WsfTerminalRefreshProviderLocalFailure::Admission { endpoint, source }
        }
        WsfJobJsonAsyncLocalFailure::Start(source) => {
            WsfTerminalRefreshProviderLocalFailure::Start(source)
        }
        WsfJobJsonAsyncLocalFailure::HeaderDelivery(source) => {
            WsfTerminalRefreshProviderLocalFailure::HeaderDelivery(source)
        }
        WsfJobJsonAsyncLocalFailure::BodyDelivery(source) => {
            WsfTerminalRefreshProviderLocalFailure::BodyDelivery(source)
        }
    }
}

/// Convert one impossible endpoint/value pairing into a typed local failure.
fn contract_failure<F>(
    mismatch: WsfTerminalRefreshCompletionMismatch<F>,
) -> WsfTerminalRefreshProviderLocalFailure {
    let (expected, status, completion) = mismatch.into_parts();
    let (endpoint, _) = (*completion).into_parts();
    WsfTerminalRefreshProviderLocalFailure::UnexpectedCompletion {
        expected,
        status,
        endpoint,
    }
}

#[cfg(test)]
#[path = "wsf_terminal_refresh_async_provider_tests.rs"]
pub(crate) mod tests;
