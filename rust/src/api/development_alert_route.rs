//! Bind the development alert registration to the existing native Bulletin model cache.
//!
//! The source handler performs `generateIndex`, create-only `getOrCreate`, and public
//! `serialize` in that order. New-model notification work remains held as typed custody;
//! this source-only owner does not start notification, database, or transport effects.

use crate::{
    contract::generated_backend_operations::BackendHttpOperation,
    jobs::wsf_bulletin_cache::{
        WsfBulletinCache, WsfBulletinCacheError, WsfBulletinCreationNotification, WsfBulletinInput,
        WsfBulletinNormalizationAuthority, WsfSerializedBulletin,
    },
    js_number_text,
};

use super::ordinary_api_dispatch::{
    OrdinaryApiEndpoint, OrdinaryApiResolution, OrdinaryApiResolutionKind,
};

const DEVELOPMENT_ALERT_OPERATION: &str = "http.api-debug.post.api-debug-alert";

/// Preserve every reason this route owner must return to ordinary middleware.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DevelopmentAlertDispatchHandoff {
    OrdinaryMiddleware,
    NotDevelopmentAlert,
}

/// Carry either the exact registered alert route or a nonterminal handoff.
pub enum DevelopmentAlertDispatch {
    Route(DevelopmentAlertRoute),
    Handoff(DevelopmentAlertDispatchHandoff),
}

/// Bind one generated development-only registration to its native model owner.
pub struct DevelopmentAlertRoute {
    operation: &'static BackendHttpOperation,
}

impl DevelopmentAlertRoute {
    /// Return the canonical generated operation selected by ordinary routing.
    pub const fn operation(&self) -> &'static BackendHttpOperation {
        self.operation
    }

    /// Perform create-only cache selection and serialize the retained Bulletin model.
    pub fn execute<A>(
        self,
        input: &WsfBulletinInput,
        cache: &mut WsfBulletinCache,
        authority: &mut A,
    ) -> Result<DevelopmentAlertExecution, DevelopmentAlertRouteError<A::HtmlError>>
    where
        A: WsfBulletinNormalizationAuthority,
    {
        execute_development_alert_input(input, cache, authority)
    }
}

/// Execute the source create-only model step independently of HTTP response ownership.
pub fn execute_development_alert_input<A>(
    input: &WsfBulletinInput,
    cache: &mut WsfBulletinCache,
    authority: &mut A,
) -> Result<DevelopmentAlertExecution, DevelopmentAlertRouteError<A::HtmlError>>
where
    A: WsfBulletinNormalizationAuthority,
{
    let index = generate_index(input).map_err(DevelopmentAlertRouteError::Bulletin)?;
    // cache hits bypass constructor normalization exactly like getOrCreate
    if let Some(bulletin) = cache.get(&index) {
        return Ok(DevelopmentAlertExecution {
            serialized: bulletin.serialize(authority),
            creation_notification: None,
        });
    }
    let mut update = cache
        .get_or_update(input, authority)
        .map_err(DevelopmentAlertRouteError::Bulletin)?;
    // the repeated native index must identify the same previously absent key
    if !update.was_created {
        return Err(DevelopmentAlertRouteError::CacheIdentityMismatch);
    }
    let notification = update
        .creation_notification
        .take()
        .ok_or(DevelopmentAlertRouteError::CacheIdentityMismatch)?;
    Ok(DevelopmentAlertExecution {
        serialized: update.bulletin.serialize(authority),
        creation_notification: Some(notification),
    })
}

/// Return the public serialization while retaining detached constructor work as custody.
#[must_use = "new Bulletin construction may carry held notification custody"]
pub struct DevelopmentAlertExecution {
    pub serialized: WsfSerializedBulletin,
    pub creation_notification: Option<WsfBulletinCreationNotification>,
}

/// Separate native Bulletin failures from an impossible duplicated-index divergence.
#[derive(Debug, PartialEq)]
pub enum DevelopmentAlertRouteError<E> {
    Bulletin(WsfBulletinCacheError<E>),
    CacheIdentityMismatch,
}

/// Select only the exact development alert operation from a sealed ordinary resolution.
pub fn dispatch_development_alert(
    resolution: &OrdinaryApiResolution<'_, '_>,
) -> DevelopmentAlertDispatch {
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => {
            return DevelopmentAlertDispatch::Handoff(
                DevelopmentAlertDispatchHandoff::OrdinaryMiddleware,
            );
        }
    };
    // neighboring debug operations remain owned by their existing dispatchers
    if operation.id != DEVELOPMENT_ALERT_OPERATION || operation.surface != "api-debug" {
        return DevelopmentAlertDispatch::Handoff(
            DevelopmentAlertDispatchHandoff::NotDevelopmentAlert,
        );
    }
    DevelopmentAlertDispatch::Route(DevelopmentAlertRoute { operation })
}

/// Reproduce Bulletin.generateIndex before the cache owner repeats it on construction.
fn generate_index<E>(input: &WsfBulletinInput) -> Result<String, WsfBulletinCacheError<E>> {
    let date = js_number_text::number_to_string(input.date)
        .map_err(|_| WsfBulletinCacheError::IndexProjection)?;
    Ok(format!(
        "{}-{}-{}",
        input.terminal_id,
        date.as_str(),
        input.title
    ))
}

#[cfg(test)]
#[path = "development_alert_route_tests.rs"]
mod tests;
