//! Test-only confirmed safe action, with no mutation or physical effect.
//!
//! Only the sealed canonical test registration constructs the calling route.

use std::{convert::Infallible, future::Future};

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::{
            AdminConfirmationAction, AdminConfirmationComparison, AdminTypedConfirmationBody,
            AdminTypedConfirmationDecision, AdminTypedConfirmationEffects,
            require_admin_typed_confirmation,
        },
        application_auth::AuthorizedUser,
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// Exact ordinary private response from the test-only fixture handler.
pub struct AdminTestSafeConfirmationResponse {
    pub status: u16,
    pub x_robots_tag: Option<&'static str>,
    representation: Vec<u8>,
}

impl AdminTestSafeConfirmationResponse {
    pub const CACHE_CONTROL: &'static str = "no-store";
    pub const CONTENT_TYPE: &'static str = "application/json; charset=utf-8";

    /// Lend the exact ordinary envelope bytes.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Finalize the source's ordinary buffered POST response.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: "POST",
                status: self.status,
                body: Some(&self.representation),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// Fix the source test fixture's server-owned confirmation target.
struct FixtureConfirmation<'a, E> {
    effects: &'a E,
}

impl<E: OwnerIdentityEffects> OwnerIdentityEffects for FixtureConfirmation<'_, E> {
    type Error = E::Error;

    /// Delegate the installed owner cache clock.
    fn now_ms(&self) -> u64 {
        self.effects.now_ms()
    }

    /// Delegate the already-validated token's identity lookup.
    fn user_info<'effect>(
        &'effect self,
        token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.effects.user_info(token)
    }

    /// Delegate the current compatibility identity read.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.effects.user_email(subject)
    }
}

impl<E: AdminConfirmationComparison> AdminConfirmationComparison for FixtureConfirmation<'_, E> {
    /// Delegate the installed timing-safe equality primitive.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: OwnerIdentityEffects + AdminConfirmationComparison> AdminTypedConfirmationEffects
    for FixtureConfirmation<'_, E>
{
    type TargetError = Infallible;

    /// Use the exact source fixture identity, never caller target selection.
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(Some("fixture:confirmation".into()))
    }
}

/// Execute the real owner-first typed confirmation and then the harmless fixture response.
pub(super) async fn run_test_safe_confirmation<
    E: OwnerIdentityEffects + AdminConfirmationComparison,
>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    status: impl FnOnce() -> WsfStatus,
    effects: &E,
) -> Result<AdminTestSafeConfirmationResponse, ScheduleWireError> {
    let decision = require_admin_typed_confirmation(
        authorizer,
        user,
        AdminConfirmationAction::TestSafeMutation,
        body,
        &FixtureConfirmation { effects },
    )
    .await;
    let wsf_status = status();
    let mut writer = ScheduleJsonWriter::new();
    let (http_status, x_robots_tag) = match decision {
        AdminTypedConfirmationDecision::Continue(verified) => {
            // the source explicitly verifies that the shared boundary removed the phrase
            let removed = !verified.body.iter().any(|(key, _)| key == "confirmation");
            writer.object(|object| {
                object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
                object.field("body", |writer| {
                    writer.object(|object| {
                        object.boolean("confirmationRemoved", removed)?;
                        object.boolean("confirmed", true)
                    })
                })
            })?;
            (200, None)
        }
        AdminTypedConfirmationDecision::Respond(error) => {
            writer.object(|object| {
                object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
                object.field("body", |writer| {
                    writer.object(|object| object.string("error", error.body.value()))
                })
            })?;
            (error.status, Some(error.x_robots_tag))
        }
    };
    Ok(AdminTestSafeConfirmationResponse {
        status: http_status,
        x_robots_tag,
        representation: writer.finish(),
    })
}
