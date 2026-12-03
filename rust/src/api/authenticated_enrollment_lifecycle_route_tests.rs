use super::*;
use crate::persistence::native_subject_policy_transaction::ManagedNativePolicyError;
use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

/// poll only inert admissions that settle without physical activity
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert admission did not settle"),
    }
}

struct Admission {
    parent: Result<bool, ()>,
    automatic: Result<bool, ()>,
    trace: Vec<&'static str>,
}

impl AuthenticatedEnrollmentAdmission for Admission {
    type Error = ();

    /// capture parent feature admission before any child feature check
    fn leaderboards_enabled<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, ()>> + Send + 'a {
        assert_eq!(subject, "auth0|inert-subject");
        self.trace.push("parent");
        ready(self.parent)
    }

    /// capture the child feature check with the same authenticated subject
    fn automatic_checkins_enabled<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, ()>> + Send + 'a {
        assert_eq!(subject, "auth0|inert-subject");
        self.trace.push("automatic");
        ready(self.automatic)
    }
}

/// verify parent denial never reaches the child admission and internal errors remain fixed
#[test]
fn lifecycle_admission_preserves_subject_and_middleware_order() {
    // exercise every meaningful admitted, denied and unavailable pair
    for (parent, automatic, expected, trace) in [
        (
            Ok(false),
            Ok(true),
            Err(Failure::ResourceNotFound),
            &["parent"][..],
        ),
        (
            Err(()),
            Ok(true),
            Err(Failure::InternalError),
            &["parent"][..],
        ),
        (
            Ok(true),
            Ok(false),
            Err(Failure::ResourceNotFound),
            &["parent", "automatic"][..],
        ),
        (
            Ok(true),
            Err(()),
            Err(Failure::InternalError),
            &["parent", "automatic"][..],
        ),
        (Ok(true), Ok(true), Ok(()), &["parent", "automatic"][..]),
    ] {
        let mut fixture = Admission {
            parent,
            automatic,
            trace: Vec::new(),
        };
        assert_eq!(settle(admit(&mut fixture, "auth0|inert-subject")), expected);
        assert_eq!(fixture.trace.as_slice(), trace);
    }
}

/// distinguish fixed callback rejection from failed cleanup or unknown commit
#[test]
fn create_failure_never_reports_fixed_rejection_after_failed_cleanup() {
    let reject = NativeEnrollmentCreateRejection::AutomaticPolicyDisabled;
    let callback_error = |cleanup_failure| {
        NativeEnrollmentCreateServiceError::<(), ()>::Managed(ManagedNativePolicyError {
            attempt: 1,
            failure: ManagedNativePolicyFailure::Callback(
                NativeEnrollmentCreateServiceCallbackError::Transition(
                    NativeEnrollmentCreateError::Rejected(reject),
                ),
            ),
            cleanup_failure,
        })
    };
    assert_eq!(
        create_failure(callback_error(None)),
        Failure::AutomaticPolicyDisabled
    );
    assert_eq!(
        create_failure(callback_error(Some(()))),
        Failure::InternalError
    );
    assert_eq!(
        create_failure(NativeEnrollmentCreateServiceError::<(), ()>::Managed(
            ManagedNativePolicyError {
                attempt: 1,
                failure: ManagedNativePolicyFailure::Commit(()),
                cleanup_failure: None,
            }
        )),
        Failure::InternalError
    );
    assert_eq!(
        create_failure(NativeEnrollmentCreateServiceError::<(), ()>::Preparation(
            NativeEnrollmentCreateRejection::UnsupportedOs
        )),
        Failure::UnsupportedOs
    );
}
