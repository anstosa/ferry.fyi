//! Request-scoped current-user persistence composition with retained write custody.

use std::{
    cmp::Ordering,
    convert::Infallible,
    future::Future,
    mem,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::{
    ticket_lookup_ids::{TicketLookupUrlParser, get_saved_ticket_lookup_id},
    user_read::{self, UserReadEffects, UserSettingsProjection, UserSettingsReadRequest},
    user_update::{
        self, UserUpdateEffects, UserUpdateNormalizedMetadata, UserUpdateSettingsRequest,
        UserUpdateSettingsState,
    },
};
use crate::contract::generated_supporter::{SupporterLifecycleState, SupporterSummary};
use crate::persistence::{
    supporter_runtime_read::{SupporterRuntimeRead, SupporterRuntimeReadError, supporter_summary},
    user_settings_sql::{
        UserSettingsSqlError, UserSettingsSqlRow, UserSettingsSqlTransport,
        find_or_create_user_settings, normalize_user_update_metadata, project_user_settings_read,
        project_user_settings_update, save_user_read_metadata, save_user_update_with_ticket_intent,
    },
    user_ticket_cache_sql::{
        UserTicketCacheSqlError, UserTicketCacheSqlTransport, delete_unsaved_user_tickets,
    },
};

/// classify request-local state misuse without exposing account data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserSettingsSessionError {
    AlreadyStarted,
    Busy,
    InvalidDefaults,
    NotLoaded,
    SubjectMismatch,
}

/// retain exact persistence, projection, ticket, supporter, and session failures.
#[derive(Debug)]
pub enum UserSettingsApplicationError<Settings, Ticket, Supporter> {
    Settings(UserSettingsSqlError<Settings>),
    Projection(UserSettingsSqlError<Infallible>),
    Ticket(UserTicketCacheSqlError<Ticket>),
    Supporter(Supporter),
    Session(UserSettingsSessionError),
}

/// physical runtime ports selected only by the eventual mounted application owner.
pub trait UserSettingsApplicationOwner: TicketLookupUrlParser + Send + Sync + 'static {
    type SettingsTransport: UserSettingsSqlTransport + 'static;
    type TicketTransport: UserTicketCacheSqlTransport + 'static;
    type SupporterTransport: SupporterRuntimeRead + 'static;

    /// create one request-owned settings driver without issuing a query.
    fn settings_transport(&self) -> Self::SettingsTransport;

    /// create one account-scoped ticket driver without issuing a query.
    fn ticket_transport(&self) -> Self::TicketTransport;

    /// borrow the canonical route topology used by metadata migration.
    fn route_terminal_groups(&self) -> &[Vec<String>];

    /// compare route IDs through the process's actual localeCompare authority.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering;

    /// create one read-only supporter driver without allocating billing identity.
    fn supporter_transport(&self) -> Self::SupporterTransport;

    /// admit owned work before returning its observer and retain it through settlement.
    fn spawn_user_settings_task(&self, task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>);
}

type SettingsError<O> =
    <<O as UserSettingsApplicationOwner>::SettingsTransport as UserSettingsSqlTransport>::Error;
type TicketError<O> =
    <<O as UserSettingsApplicationOwner>::TicketTransport as UserTicketCacheSqlTransport>::Error;
type ApplicationError<O> = UserSettingsApplicationError<
    SettingsError<O>,
    TicketError<O>,
    SupporterRuntimeReadError<
        <<O as UserSettingsApplicationOwner>::SupporterTransport as SupporterRuntimeRead>::Error,
    >,
>;

struct LoadedSettings<T> {
    row: UserSettingsSqlRow,
    subject: String,
    transport: T,
}

enum RequestSession<T> {
    Empty,
    Running,
    Loaded(LoadedSettings<T>),
    Failed,
}

struct Completion<T> {
    result: Option<T>,
    waker: Option<Waker>,
}

impl<T> Default for Completion<T> {
    /// create one unpublished operation result.
    fn default() -> Self {
        Self {
            result: None,
            waker: None,
        }
    }
}

/// one noncanceling observer of independently retained application work.
pub struct UserSettingsReceipt<T> {
    completion: Arc<Mutex<Completion<T>>>,
}

impl<T> Future for UserSettingsReceipt<T> {
    type Output = T;

    /// observe one terminal value without controlling the owned task lifetime.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut completion = self
            .completion
            .lock()
            .expect("user settings completion poisoned");
        // consume the one published result
        if let Some(result) = completion.result.take() {
            return Poll::Ready(result);
        }
        completion.waker = Some(context.waker().clone());
        Poll::Pending
    }
}

/// one request-local bridge retaining its exact settings row and driver.
pub struct UserSettingsApplication<O: UserSettingsApplicationOwner> {
    owner: Arc<O>,
    session: Arc<Mutex<RequestSession<O::SettingsTransport>>>,
}

impl<O: UserSettingsApplicationOwner> UserSettingsApplication<O> {
    /// create one isolated request owner with no loaded account row.
    pub fn new(owner: O) -> Self {
        Self {
            owner: Arc::new(owner),
            session: Arc::new(Mutex::new(RequestSession::Empty)),
        }
    }

    /// admit one operation into runtime custody before exposing its observer.
    fn issue<T: Send + 'static>(
        &self,
        operation: impl Future<Output = T> + Send + 'static,
    ) -> UserSettingsReceipt<T> {
        let completion = Arc::new(Mutex::new(Completion::default()));
        let publish = Arc::clone(&completion);
        self.owner.spawn_user_settings_task(Box::pin(async move {
            let result = operation.await;
            let waker = {
                let mut completion = publish.lock().expect("user settings completion poisoned");
                completion.result = Some(result);
                completion.waker.take()
            };
            // wake only after releasing the publication lock
            if let Some(waker) = waker {
                waker.wake();
            }
        }));
        UserSettingsReceipt { completion }
    }

    /// reserve the request session for its one subject-scoped initial load.
    fn reserve_empty(
        session: &Mutex<RequestSession<O::SettingsTransport>>,
    ) -> Result<(), UserSettingsSessionError> {
        let mut current = session.lock().expect("user settings session poisoned");
        match mem::replace(&mut *current, RequestSession::Running) {
            RequestSession::Empty => Ok(()),
            RequestSession::Running => {
                *current = RequestSession::Running;
                Err(UserSettingsSessionError::Busy)
            }
            RequestSession::Loaded(loaded) => {
                *current = RequestSession::Loaded(loaded);
                Err(UserSettingsSessionError::AlreadyStarted)
            }
            RequestSession::Failed => {
                *current = RequestSession::Failed;
                Err(UserSettingsSessionError::AlreadyStarted)
            }
        }
    }

    /// verify a secondary effect against the exact loaded account subject.
    fn verify_loaded_subject(
        session: &Mutex<RequestSession<O::SettingsTransport>>,
        subject: &str,
    ) -> Result<(), UserSettingsSessionError> {
        let current = session.lock().expect("user settings session poisoned");
        match &*current {
            RequestSession::Loaded(loaded) if loaded.subject == subject => Ok(()),
            RequestSession::Loaded(_) => Err(UserSettingsSessionError::SubjectMismatch),
            RequestSession::Running => Err(UserSettingsSessionError::Busy),
            RequestSession::Empty | RequestSession::Failed => {
                Err(UserSettingsSessionError::NotLoaded)
            }
        }
    }

    /// load and retain one exact row and driver for the read handler.
    fn start_read(
        &self,
        request: UserSettingsReadRequest<'_>,
    ) -> UserSettingsReceipt<Result<UserSettingsProjection, ApplicationError<O>>> {
        let subject = request.subject.to_owned();
        let defaults_valid = request.defaults == user_read::UserSettingsReadDefaults::default();
        let owner = Arc::clone(&self.owner);
        let session = Arc::clone(&self.session);
        self.issue(async move {
            // reject widened defaults before creating or querying a transport
            if !defaults_valid {
                return Err(UserSettingsApplicationError::Session(
                    UserSettingsSessionError::InvalidDefaults,
                ));
            }
            Self::reserve_empty(&session).map_err(UserSettingsApplicationError::Session)?;
            let mut transport = owner.settings_transport();
            let row = match find_or_create_user_settings(&mut transport, &subject).await {
                Ok(row) => row,
                Err(error) => {
                    *session.lock().expect("user settings session poisoned") =
                        RequestSession::Failed;
                    return Err(UserSettingsApplicationError::Settings(error));
                }
            };
            let projection = match project_user_settings_read(&row, owner.route_terminal_groups()) {
                Ok(projection) => projection,
                Err(error) => {
                    *session.lock().expect("user settings session poisoned") =
                        RequestSession::Failed;
                    return Err(UserSettingsApplicationError::Projection(error));
                }
            };
            *session.lock().expect("user settings session poisoned") =
                RequestSession::Loaded(LoadedSettings {
                    row,
                    subject,
                    transport,
                });
            Ok(projection)
        })
    }

    /// load and retain one exact row and driver for the update handler.
    fn start_update(
        &self,
        request: UserUpdateSettingsRequest<'_>,
    ) -> UserSettingsReceipt<Result<UserUpdateSettingsState, ApplicationError<O>>> {
        let subject = request.subject.to_owned();
        let defaults_valid = request.defaults == user_update::UserUpdateSettingsDefaults::default();
        let owner = Arc::clone(&self.owner);
        let session = Arc::clone(&self.session);
        self.issue(async move {
            // reject widened defaults before creating or querying a transport
            if !defaults_valid {
                return Err(UserSettingsApplicationError::Session(
                    UserSettingsSessionError::InvalidDefaults,
                ));
            }
            Self::reserve_empty(&session).map_err(UserSettingsApplicationError::Session)?;
            let mut transport = owner.settings_transport();
            let row = match find_or_create_user_settings(&mut transport, &subject).await {
                Ok(row) => row,
                Err(error) => {
                    *session.lock().expect("user settings session poisoned") =
                        RequestSession::Failed;
                    return Err(UserSettingsApplicationError::Settings(error));
                }
            };
            let projection = match project_user_settings_update(&row, owner.route_terminal_groups())
            {
                Ok(projection) => projection,
                Err(error) => {
                    *session.lock().expect("user settings session poisoned") =
                        RequestSession::Failed;
                    return Err(UserSettingsApplicationError::Projection(error));
                }
            };
            *session.lock().expect("user settings session poisoned") =
                RequestSession::Loaded(LoadedSettings {
                    row,
                    subject,
                    transport,
                });
            Ok(projection)
        })
    }

    /// retain the loaded session through one settings mutation.
    fn save_read(
        &self,
        subject: &str,
        metadata: &user_read::UserReadNormalizedMetadata,
    ) -> UserSettingsReceipt<Result<(), ApplicationError<O>>> {
        let subject = subject.to_owned();
        let metadata = metadata.clone();
        let session = Arc::clone(&self.session);
        self.issue(async move {
            let current = {
                let mut current = session.lock().expect("user settings session poisoned");
                mem::replace(&mut *current, RequestSession::Running)
            };
            let RequestSession::Loaded(mut loaded) = current else {
                // distinguish concurrent custody from an absent loaded row
                let error = if matches!(current, RequestSession::Running) {
                    UserSettingsSessionError::Busy
                } else {
                    UserSettingsSessionError::NotLoaded
                };
                *session.lock().expect("user settings session poisoned") = current;
                return Err(UserSettingsApplicationError::Session(error));
            };
            // preserve the loaded session when a caller supplies another subject
            if loaded.subject != subject {
                *session.lock().expect("user settings session poisoned") =
                    RequestSession::Loaded(loaded);
                return Err(UserSettingsApplicationError::Session(
                    UserSettingsSessionError::SubjectMismatch,
                ));
            }
            let result = save_user_read_metadata(&mut loaded.transport, &mut loaded.row, &metadata)
                .await
                .map(|_| ())
                .map_err(UserSettingsApplicationError::Settings);
            // a failed driver write retires this request session without replay
            if result.is_ok() {
                *session.lock().expect("user settings session poisoned") =
                    RequestSession::Loaded(loaded);
            } else {
                *session.lock().expect("user settings session poisoned") = RequestSession::Failed;
            }
            result
        })
    }

    /// retain the loaded session through one settings and favorites mutation.
    fn save_update(
        &self,
        subject: &str,
        metadata: &UserUpdateNormalizedMetadata,
        favorite_route_ids: Option<&[String]>,
        legacy_ticket_write: bool,
    ) -> UserSettingsReceipt<Result<(), ApplicationError<O>>> {
        let subject = subject.to_owned();
        let metadata = metadata.clone();
        let favorite_route_ids = favorite_route_ids.map(<[String]>::to_vec);
        let session = Arc::clone(&self.session);
        self.issue(async move {
            let current = {
                let mut current = session.lock().expect("user settings session poisoned");
                mem::replace(&mut *current, RequestSession::Running)
            };
            let RequestSession::Loaded(mut loaded) = current else {
                // distinguish concurrent custody from an absent loaded row
                let error = if matches!(current, RequestSession::Running) {
                    UserSettingsSessionError::Busy
                } else {
                    UserSettingsSessionError::NotLoaded
                };
                *session.lock().expect("user settings session poisoned") = current;
                return Err(UserSettingsApplicationError::Session(error));
            };
            // preserve the loaded session when a caller supplies another subject
            if loaded.subject != subject {
                *session.lock().expect("user settings session poisoned") =
                    RequestSession::Loaded(loaded);
                return Err(UserSettingsApplicationError::Session(
                    UserSettingsSessionError::SubjectMismatch,
                ));
            }
            let result = save_user_update_with_ticket_intent(
                &mut loaded.transport,
                &mut loaded.row,
                &metadata,
                favorite_route_ids.as_deref(),
                legacy_ticket_write,
            )
            .await
            .map(|_| ())
            .map_err(UserSettingsApplicationError::Settings);
            // a failed driver write retires this request session without replay
            if result.is_ok() {
                *session.lock().expect("user settings session poisoned") =
                    RequestSession::Loaded(loaded);
            } else {
                *session.lock().expect("user settings session poisoned") = RequestSession::Failed;
            }
            result
        })
    }

    /// retain one issued account-scoped ticket prune independently of its observer.
    fn prune_tickets(
        &self,
        subject: &str,
        saved_ticket_lookup_ids: &[String],
    ) -> UserSettingsReceipt<Result<(), ApplicationError<O>>> {
        let subject = subject.to_owned();
        let saved_ticket_lookup_ids = saved_ticket_lookup_ids.to_vec();
        let owner = Arc::clone(&self.owner);
        let session = Arc::clone(&self.session);
        self.issue(async move {
            Self::verify_loaded_subject(&session, &subject)
                .map_err(UserSettingsApplicationError::Session)?;
            let mut transport = owner.ticket_transport();
            delete_unsaved_user_tickets(&mut transport, &subject, &saved_ticket_lookup_ids)
                .await
                .map_err(UserSettingsApplicationError::Ticket)
        })
    }
}

impl<O: UserSettingsApplicationOwner> UserReadEffects for UserSettingsApplication<O> {
    type Error = ApplicationError<O>;

    /// find, normalize, and retain one settings row and its exact driver.
    fn read_settings<'effect>(
        &'effect self,
        request: UserSettingsReadRequest<'effect>,
    ) -> impl Future<Output = Result<UserSettingsProjection, Self::Error>> + Send + 'effect {
        self.start_read(request)
    }

    /// delegate the exact process locale comparison.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        self.owner.compare_favorite_route_ids(left, right)
    }

    /// persist normalization on the retained row and driver without a reread.
    fn update_app_metadata<'effect>(
        &'effect self,
        subject: &'effect str,
        app_metadata: &'effect user_read::UserReadNormalizedMetadata,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.save_read(subject, app_metadata)
    }

    /// read the actual source summary after the verified settings effect.
    async fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> Result<user_read::SupporterSummary, Self::Error> {
        Self::verify_loaded_subject(&self.session, subject)
            .map_err(UserSettingsApplicationError::Session)?;
        supporter_summary(&mut self.owner.supporter_transport(), subject)
            .await
            .map(read_supporter_summary)
            .map_err(UserSettingsApplicationError::Supporter)
    }
}

impl<O: UserSettingsApplicationOwner> UserUpdateEffects for UserSettingsApplication<O> {
    type Error = ApplicationError<O>;

    /// find, normalize, and retain one settings row and its exact driver.
    fn find_or_create_settings<'effect>(
        &'effect self,
        request: UserUpdateSettingsRequest<'effect>,
    ) -> impl Future<Output = Result<UserUpdateSettingsState, Self::Error>> + Send + 'effect {
        self.start_update(request)
    }

    /// delegate the exact process locale comparison.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        self.owner.compare_favorite_route_ids(left, right)
    }

    /// normalize submitted or merged metadata through the accepted ordered owner.
    fn normalize_app_metadata(
        &self,
        input: &user_update::UserUpdateJson,
    ) -> Option<UserUpdateNormalizedMetadata> {
        normalize_user_update_metadata(input, self.owner.route_terminal_groups())
            .ok()
            .flatten()
    }

    /// apply the canonical saved-ticket QR and lookup-ID policy.
    fn saved_ticket_lookup_id(&self, saved_ticket: &str) -> String {
        get_saved_ticket_lookup_id(saved_ticket, self.owner.as_ref())
    }

    /// persist on the retained row and driver without a reread.
    fn update_settings<'effect>(
        &'effect self,
        subject: &'effect str,
        app_metadata: &'effect UserUpdateNormalizedMetadata,
        favorite_route_ids: Option<&'effect [String]>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.save_update(subject, app_metadata, favorite_route_ids, false)
    }

    /// label legacy replacement for the owning persistence guard
    fn update_settings_with_ticket_intent<'effect>(
        &'effect self,
        subject: &'effect str,
        app_metadata: &'effect UserUpdateNormalizedMetadata,
        favorite_route_ids: Option<&'effect [String]>,
        legacy_ticket_write: bool,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.save_update(
            subject,
            app_metadata,
            favorite_route_ids,
            legacy_ticket_write,
        )
    }

    /// preserve the typed wallet conflict across driver abstraction
    fn is_ticket_wallet_conflict(&self, error: &Self::Error) -> bool {
        matches!(error, UserSettingsApplicationError::Settings(UserSettingsSqlError::Update(inner))
            if O::SettingsTransport::is_ticket_wallet_conflict(inner))
    }

    /// prune only the verified account through the accepted typed SQL owner.
    fn delete_unsaved_user_tickets<'effect>(
        &'effect self,
        subject: &'effect str,
        saved_ticket_lookup_ids: &'effect [String],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.prune_tickets(subject, saved_ticket_lookup_ids)
    }

    /// read the actual source summary after the verified settings and prune effects.
    async fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> Result<user_update::SupporterSummary, Self::Error> {
        Self::verify_loaded_subject(&self.session, subject)
            .map_err(UserSettingsApplicationError::Session)?;
        supporter_summary(&mut self.owner.supporter_transport(), subject)
            .await
            .map(update_supporter_summary)
            .map_err(UserSettingsApplicationError::Supporter)
    }
}

/// map one shared lifecycle to the read generated type.
const fn read_lifecycle(value: SupporterLifecycleState) -> user_read::SupporterLifecycleState {
    match value {
        SupporterLifecycleState::Active => user_read::SupporterLifecycleState::Active,
        SupporterLifecycleState::BillingIssue => user_read::SupporterLifecycleState::BillingIssue,
        SupporterLifecycleState::CancelledActive => {
            user_read::SupporterLifecycleState::CancelledActive
        }
        SupporterLifecycleState::Expired => user_read::SupporterLifecycleState::Expired,
        SupporterLifecycleState::Grace => user_read::SupporterLifecycleState::Grace,
        SupporterLifecycleState::None => user_read::SupporterLifecycleState::None,
        SupporterLifecycleState::Refunded => user_read::SupporterLifecycleState::Refunded,
        SupporterLifecycleState::Revoked => user_read::SupporterLifecycleState::Revoked,
        SupporterLifecycleState::UnknownInactive => {
            user_read::SupporterLifecycleState::UnknownInactive
        }
    }
}

/// map one shared lifecycle to the update generated type.
const fn update_lifecycle(value: SupporterLifecycleState) -> user_update::SupporterLifecycleState {
    match value {
        SupporterLifecycleState::Active => user_update::SupporterLifecycleState::Active,
        SupporterLifecycleState::BillingIssue => user_update::SupporterLifecycleState::BillingIssue,
        SupporterLifecycleState::CancelledActive => {
            user_update::SupporterLifecycleState::CancelledActive
        }
        SupporterLifecycleState::Expired => user_update::SupporterLifecycleState::Expired,
        SupporterLifecycleState::Grace => user_update::SupporterLifecycleState::Grace,
        SupporterLifecycleState::None => user_update::SupporterLifecycleState::None,
        SupporterLifecycleState::Refunded => user_update::SupporterLifecycleState::Refunded,
        SupporterLifecycleState::Revoked => user_update::SupporterLifecycleState::Revoked,
        SupporterLifecycleState::UnknownInactive => {
            user_update::SupporterLifecycleState::UnknownInactive
        }
    }
}

/// map the canonical source summary into the read generated type.
fn read_supporter_summary(value: SupporterSummary) -> user_read::SupporterSummary {
    user_read::SupporterSummary {
        active: value.active,
        active_until: value.active_until,
        ads_enabled: value.ads_enabled,
        lifecycle_state: read_lifecycle(value.lifecycle_state),
        resolved: value.resolved,
        revision: value.revision,
    }
}

/// map the canonical source summary into the update generated type.
fn update_supporter_summary(value: SupporterSummary) -> user_update::SupporterSummary {
    user_update::SupporterSummary {
        active: value.active,
        active_until: value.active_until,
        ads_enabled: value.ads_enabled,
        lifecycle_state: update_lifecycle(value.lifecycle_state),
        resolved: value.resolved,
        revision: value.revision,
    }
}

#[cfg(test)]
#[path = "user_settings_application_tests.rs"]
mod tests;
