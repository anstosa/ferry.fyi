//! Bind the exact guarded status permit to access, service and output validation.

use std::future::Future;

use super::super::{
    native_ingress_gate::{NativeBodyFreeEndpoint, NativeBodyFreePermit},
    native_policy_status::{
        NativePolicyStatusHandlerFailure, NativePolicyStatusHttpResponse, NativePolicyStatusValue,
        parse_automatic_native_policy_status_v1, project_native_policy_status_handler_failure,
        project_native_policy_status_response,
    },
    rate_limit::{Draft8Headers, IpPartition},
};
use super::{
    AuthorizedNativeAccess, NativeAccessEffects, NativeAccessOperation, NativeAccessRefusal,
    authorize_native_body_free,
};

/// Borrow a handler-owned raw status value only for exact output validation.
pub trait NativeStatusHandlerResponse {
    /// Expose the decoded own-field view without returning service bytes.
    fn as_status_value(&self) -> NativePolicyStatusValue<'_>;
}

/// Keep external status effects behind the already-authorized context.
pub trait NativeStatusEffects: NativeAccessEffects {
    type Output: NativeStatusHandlerResponse;

    /// Resolve status once for the verified authentication context.
    fn get_status(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<Self::Output, NativePolicyStatusHandlerFailure>> + Send;
}

/// Reject a config or revoke permit before any rate, auth or handler effect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WrongNativeStatusEndpoint;

/// Retain every reached rate header beside the terminal status result.
pub struct NativeStatusDispatchReport {
    result: Result<NativePolicyStatusHttpResponse, NativeAccessRefusal>,
    rate_headers: [Option<Draft8Headers>; 4],
}

impl NativeStatusDispatchReport {
    /// Consume one sealed dispatch report into its validated result and reached limits.
    pub fn into_parts(
        self,
    ) -> (
        Result<NativePolicyStatusHttpResponse, NativeAccessRefusal>,
        [Option<Draft8Headers>; 4],
    ) {
        (self.result, self.rate_headers)
    }

    /// Construct an isolated report fixture without opening production construction.
    #[cfg(test)]
    pub(crate) fn test_report(
        result: Result<NativePolicyStatusHttpResponse, NativeAccessRefusal>,
        rate_headers: [Option<Draft8Headers>; 4],
    ) -> Self {
        Self {
            result,
            rate_headers,
        }
    }
}

/// Consume one exact status permit and validate all later handler output.
pub async fn dispatch_native_status<E: NativeStatusEffects>(
    permit: NativeBodyFreePermit,
    ip: IpPartition,
    authorization: Option<&str>,
    effects: &mut E,
) -> Result<NativeStatusDispatchReport, WrongNativeStatusEndpoint> {
    // another guarded body-free subtype grants no status effects
    if permit.endpoint() != NativeBodyFreeEndpoint::Status {
        return Err(WrongNativeStatusEndpoint);
    }
    let access = authorize_native_body_free(permit, ip, authorization, effects).await;
    let result = match access.decision {
        Err(refusal) => Err(refusal),
        Ok(authorized) => {
            debug_assert_eq!(authorized.operation(), NativeAccessOperation::Status);
            // retain the verified generation before transferring handler custody
            let authentication_generation = authorized.generation() as f64;
            let response = match effects.get_status(authorized).await {
                Ok(raw) => project_native_policy_status_response(
                    parse_automatic_native_policy_status_v1(&raw.as_status_value()),
                    authentication_generation,
                ),
                Err(failure) => {
                    project_native_policy_status_handler_failure(failure, authentication_generation)
                }
            };
            Ok(response)
        }
    };
    Ok(NativeStatusDispatchReport {
        result,
        rate_headers: access.rate_headers,
    })
}

#[cfg(test)]
#[path = "native_status_dispatch_tests.rs"]
mod tests;
