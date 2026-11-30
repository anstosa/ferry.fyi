//! Exercise actual mutation-family composition using the shared inert owner-refusal fixture.

use super::*;
use crate::{
    api::{
        admin_business_ordinary_dispatch::AdminBusinessDispatchBody,
        admin_notification_send::{
            AdminNotificationSendEffects, AdminNotificationSendInput, AdminNotificationSendResult,
        },
        ordinary_admin_business_mutation_composition_application::{
            OrdinaryAdminBusinessMutationHandoff, OrdinaryAdminBusinessMutationPorts,
            execute_ordinary_admin_business_mutation_composition_terminal,
        },
    },
    http::admin_typed_confirmation::AdminTypedConfirmationBody,
};

impl AdminNotificationSendEffects for Effects {
    type SendError = ();

    /// The owner-refusal fixture must never reach the final send effect.
    fn send_admin_notification(
        &self,
        _: AdminNotificationSendInput,
    ) -> impl Future<Output = Result<AdminNotificationSendResult, Self::SendError>> + Send {
        self.trace.lock().unwrap().push("unexpected-send");
        ready(Err(()))
    }
}

/// Construct the sidecar separately from the admitted parser owner.
fn marker_input(marker: &str) -> AdminBusinessDispatchInput {
    let mut input = AdminBusinessDispatchInput::without_body();
    input.body =
        AdminBusinessDispatchBody::AdminConfirmation(AdminTypedConfirmationBody::Object(vec![(
            "marker".into(),
            AdminConfirmationJsonValue::String(marker.into()),
        )]));
    input
}

type CompositionResult =
    Result<Option<OrdinaryAdminBusinessMutationHandoff<'static, ()>>, OrdinaryTerminalError<()>>;

/// Borrow distinct effect owners so the fixture detects incorrect stage selection.
fn execute_mutation(
    method: &'static str,
    target: &'static str,
    input: AdminBusinessDispatchInput,
    sink: &mut Sink,
) -> (CompositionResult, [Vec<&'static str>; 4]) {
    let [content, policy, send, leaderboard] =
        std::array::from_fn(|_| Effects::new(IdentityResult::Other));
    let authorizer = OwnerAuthorizer::new();
    let user = authorized_user();
    let result = settle(
        execute_ordinary_admin_business_mutation_composition_terminal(
            parsed(method, target),
            OrdinaryRuntimeEnvironment::Production,
            input,
            OrdinaryAdminBusinessMutationPorts {
                authorizer: &authorizer,
                user: &user,
                content: &content,
                notification_policy: &policy,
                notification_send: &send,
                leaderboard: &leaderboard,
                status: &mut status,
            },
            Freshness::default(),
            sink,
        ),
    );
    (
        result,
        [content, policy, send, leaderboard].map(|effects| effects.trace.into_inner().unwrap()),
    )
}

/// Each family must enter exactly its selected owner and write at most one private response.
#[test]
fn business_mutation_composition_selects_exact_terminal_family() {
    // cover representative content, policy, preview, send and moderation registrations
    for (method, target, stage) in [
        ("POST", "/api/admin/content/announcements", 0),
        ("POST", "/api/admin/notifications/pause", 1),
        ("POST", "/api/admin/notifications/broadcast/preview", 1),
        ("POST", "/api/admin/notifications/test/send", 2),
        ("DELETE", "/api/admin/leaderboards/checkins/example", 3),
    ] {
        let mut sink = Sink::default();
        let (result, trace) = execute_mutation(method, target, marker_input("selected"), &mut sink);
        assert!(result.unwrap().is_none(), "{target}");
        assert_eq!(sink.statuses, vec![403], "{target}");
        assert_eq!(sink.bodies.len(), 1);
        // no other family may authorize or execute an effect
        for (index, observed) in trace.iter().enumerate() {
            assert_eq!(
                observed.as_slice(),
                if index == stage { &["owner"][..] } else { &[] }
            );
        }
    }
}

/// Every unselected route preserves the independently decoded confirmation sidecar.
#[test]
fn business_mutation_composition_preserves_unselected_input() {
    // cover unrelated, same-family read, malformed identifier and held preflight
    for (method, target) in [
        ("POST", "/api/admin/operations/rebuild-leaderboards"),
        ("GET", "/api/admin/content"),
        ("POST", "/api/admin/notifications/targeted/%ZZ/send"),
        ("OPTIONS", "/api/admin/content/announcements"),
    ] {
        let mut sink = Sink::default();
        let (result, trace) = execute_mutation(method, target, marker_input("held"), &mut sink);
        let handoff = result.unwrap().expect("unselected mutation lost custody");
        let AdminBusinessDispatchBody::AdminConfirmation(body) = handoff.input.body else {
            panic!("unselected mutation lost its sidecar");
        };
        assert!(
            body == AdminTypedConfirmationBody::Object(vec![(
                "marker".into(),
                AdminConfirmationJsonValue::String("held".into())
            ),])
        );
        assert!(trace.iter().all(Vec::is_empty));
        assert!(sink.statuses.is_empty());
        assert!(sink.bodies.is_empty());
    }
}

/// A selected output refusal cannot replay the route or fall through to a send.
#[test]
fn business_mutation_composition_output_error_is_terminal() {
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let (result, trace) = execute_mutation(
        "POST",
        "/api/admin/notifications/broadcast/preview",
        marker_input("selected"),
        &mut sink,
    );
    assert!(matches!(result, Err(OrdinaryTerminalError::Output(()))));
    assert_eq!(trace, [vec![], vec!["owner"], vec![], vec![]]);
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
