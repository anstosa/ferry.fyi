//! connect the ticket service to explicit fixture and blocking Wave2Go transport owners

use std::{
    future::{Future, ready},
    sync::{Arc, Mutex},
};

use super::{
    ticket_lookup_ids::{TicketLookupUrl, TicketLookupUrlParser},
    ticket_lookup_service::{TicketCacheDiagnostic, TicketLookupEffects, TicketProviderFailure},
    tickets::Ticket,
};
use crate::{
    jobs::wsf_ticket_provider::{
        WsfTicketFixtureSource, WsfTicketProjection, WsfTicketProvider, WsfTicketTransport,
    },
    persistence::{
        admin_ticket_settings_sql::AdminTicketSettingsSqlTransport,
        user_ticket_cache_sql::UserTicketCacheSqlTransport,
    },
};

/// retain the non-provider ticket service authority without manufacturing a fetch implementation
pub trait TicketLookupRepositoryEffects: TicketLookupUrlParser + Send + Sync + 'static {
    type CacheTransport: UserTicketCacheSqlTransport;
    type SettingsTransport: AdminTicketSettingsSqlTransport;

    /// sample the admitted ticket service clock
    fn now_millis(&self) -> i64;

    /// create the already scoped account repository port
    fn cache_transport(&self) -> Self::CacheTransport;

    /// create the singleton settings repository port
    fn settings_transport(&self) -> Self::SettingsTransport;

    /// record only the existing privacy-safe cache diagnostic
    fn cache_diagnostic(&self, diagnostic: TicketCacheDiagnostic);
}

/// admit blocking provider work to an explicitly selected executor
pub trait TicketLookupBlockingExecutor: Send + Sync + 'static {
    /// own work through termination and return its result without blocking the request executor
    fn execute<F>(
        &self,
        task: F,
    ) -> impl Future<Output = Result<Option<Ticket>, TicketProviderFailure>> + Send
    where
        F: FnOnce() -> Result<Option<Ticket>, TicketProviderFailure> + Send + 'static;
}

/// retain one session across all lookups using the selected physical ports
struct TicketTransportCustody<T, P> {
    provider: WsfTicketProvider,
    transport: T,
    projection: P,
}

/// source adapter whose construction depends on explicitly selected physical and executor ports
pub struct WsfTicketTransportLookupEffects<R, T, P, E> {
    repositories: R,
    custody: Arc<Mutex<TicketTransportCustody<T, P>>>,
    executor: E,
}

impl<R, T, P, E> WsfTicketTransportLookupEffects<R, T, P, E> {
    /// retain one shared session and the caller-selected blocking executor
    pub fn new(repositories: R, transport: T, projection: P, executor: E) -> Self {
        Self {
            repositories,
            custody: Arc::new(Mutex::new(TicketTransportCustody {
                provider: WsfTicketProvider::new(),
                transport,
                projection,
            })),
            executor,
        }
    }
}

impl<R, T, P, E> TicketLookupUrlParser for WsfTicketTransportLookupEffects<R, T, P, E>
where
    R: TicketLookupRepositoryEffects,
    T: Send,
    P: Send,
    E: Send + Sync,
{
    /// preserve the selected exact source url parser
    fn parse_ticket_lookup_url(&self, input: &str) -> Option<TicketLookupUrl> {
        self.repositories.parse_ticket_lookup_url(input)
    }
}

impl<R, T, P, E> TicketLookupEffects for WsfTicketTransportLookupEffects<R, T, P, E>
where
    R: TicketLookupRepositoryEffects,
    T: WsfTicketTransport + Send + 'static,
    P: WsfTicketProjection + Send + 'static,
    E: TicketLookupBlockingExecutor,
{
    type CacheTransport = R::CacheTransport;
    type SettingsTransport = R::SettingsTransport;

    /// preserve the existing clock
    fn now_millis(&self) -> i64 {
        self.repositories.now_millis()
    }

    /// preserve account-scoped sql access
    fn cache_transport(&self) -> Self::CacheTransport {
        self.repositories.cache_transport()
    }

    /// preserve singleton settings access
    fn settings_transport(&self) -> Self::SettingsTransport {
        self.repositories.settings_transport()
    }

    /// move provider and projection work into the explicitly selected blocking executor
    fn fetch_ticket(
        &self,
        lookup_id: &str,
        user_agent: &str,
    ) -> impl Future<Output = Result<Option<Ticket>, TicketProviderFailure>> + Send {
        let lookup_id = lookup_id.to_owned();
        let user_agent = user_agent.to_owned();
        let custody = Arc::clone(&self.custody);
        self.executor.execute(move || {
            // a poisoned session cannot be reused or reconstructed
            let mut custody = custody.lock().map_err(|_| TicketProviderFailure::Other)?;
            let TicketTransportCustody {
                provider,
                transport,
                projection,
            } = &mut *custody;
            provider.fetch_ticket_transport(&lookup_id, &user_agent, transport, projection)
        })
    }

    /// forward only the existing safe diagnostic class
    fn cache_diagnostic(&self, diagnostic: TicketCacheDiagnostic) {
        self.repositories.cache_diagnostic(diagnostic);
    }
}

/// retain one process-local provider and its explicit inert fixture custody
struct TicketFixtureCustody<F, P> {
    provider: WsfTicketProvider,
    fixtures: F,
    projection: P,
}

/// bind the original ticket service to the reviewed source provider without any live transport
pub struct WsfTicketFixtureLookupEffects<R, F, P> {
    repositories: R,
    custody: Mutex<TicketFixtureCustody<F, P>>,
}

impl<R, F, P> WsfTicketFixtureLookupEffects<R, F, P> {
    /// construct one shared fixture session, not a session for each account or request
    pub fn new(repositories: R, fixtures: F, projection: P) -> Self {
        Self {
            repositories,
            custody: Mutex::new(TicketFixtureCustody {
                provider: WsfTicketProvider::new(),
                fixtures,
                projection,
            }),
        }
    }
}

impl<R: TicketLookupRepositoryEffects, F: Send, P: Send> TicketLookupUrlParser
    for WsfTicketFixtureLookupEffects<R, F, P>
{
    /// delegate the already selected exact source URL parser
    fn parse_ticket_lookup_url(&self, input: &str) -> Option<TicketLookupUrl> {
        self.repositories.parse_ticket_lookup_url(input)
    }
}

impl<R, F, P> TicketLookupEffects for WsfTicketFixtureLookupEffects<R, F, P>
where
    R: TicketLookupRepositoryEffects,
    F: WsfTicketFixtureSource + Send + 'static,
    P: WsfTicketProjection + Send + 'static,
{
    type CacheTransport = R::CacheTransport;
    type SettingsTransport = R::SettingsTransport;

    /// preserve the retained service clock
    fn now_millis(&self) -> i64 {
        self.repositories.now_millis()
    }

    /// preserve account SQL scope without provider access
    fn cache_transport(&self) -> Self::CacheTransport {
        self.repositories.cache_transport()
    }

    /// preserve singleton settings scope without provider access
    fn settings_transport(&self) -> Self::SettingsTransport {
        self.repositories.settings_transport()
    }

    /// execute the existing bounded inert provider once, without awaiting while the custody lock is held
    fn fetch_ticket(
        &self,
        lookup_id: &str,
        user_agent: &str,
    ) -> impl Future<Output = Result<Option<Ticket>, TicketProviderFailure>> + Send {
        let result = match self.custody.lock() {
            Ok(mut custody) => {
                let TicketFixtureCustody {
                    provider,
                    fixtures,
                    projection,
                } = &mut *custody;
                provider.fetch_ticket(lookup_id, user_agent, fixtures, projection)
            }
            // poisoned session custody cannot be reused or reconstructed as a fallback
            Err(_) => Err(TicketProviderFailure::Other),
        };
        ready(result)
    }

    /// forward only the existing cache diagnostic class
    fn cache_diagnostic(&self, diagnostic: TicketCacheDiagnostic) {
        self.repositories.cache_diagnostic(diagnostic);
    }
}

#[cfg(test)]
#[path = "wsf_ticket_lookup_adapter_tests.rs"]
mod tests;
