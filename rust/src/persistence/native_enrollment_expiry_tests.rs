//! Compare the actual TypeScript owner's update and generation sequence.

use std::cell::RefCell;

use super::*;

const CASES: &str = include_str!("native_enrollment_expiry_cases.tsv");
const NOW: i64 = 1000;

struct Transaction<'a> {
    generation: LockedNativePolicyGeneration,
    fault: &'a str,
    events: RefCell<Vec<String>>,
}

impl LockedEnrollmentExpiryTransaction for Transaction<'_> {
    type Error = ();

    /// Verify all four mutation fields and the one common time.
    fn mark_expiry_observed(&mut self, update: EnrollmentExpiryUpdate) -> Result<(), Self::Error> {
        self.events.get_mut().push("expiry".into());
        assert!(!update.detector_enabled);
        assert_eq!(update.expiry_observed_at.get(), NOW);
        assert_eq!(update.health, NativeEnrollmentHealth::Disabled);
        assert_eq!(update.health_updated_at, update.expiry_observed_at);
        (self.fault != "expiry").then_some(()).ok_or(())
    }

    /// Record the generation read separately from selection and mutation.
    fn locked_policy_generation(&self) -> LockedNativePolicyGeneration {
        self.events.borrow_mut().push("generation".into());
        self.generation
    }

    /// Preserve the exact write intent, including an injected failure.
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.events
            .get_mut()
            .push(format!("advance:{}", next.get()));
        (self.fault != "advance").then_some(()).ok_or(())
    }
}

/// Convert a synthetic timestamp into the same time representation as the source.
fn date(value: &str) -> EnrollmentCleanupDateMilliseconds {
    EnrollmentCleanupDateMilliseconds::new(value.parse().unwrap()).unwrap()
}

/// Assert every expected trace and print deterministic output for the differential.
#[test]
fn actual_expiry_service_fixture() {
    println!("native expiry oracle begin");
    // a shared finite fixture corpus covers exactly the admitted owner operations
    for row in CASES.lines() {
        let fields = row.split('\t').collect::<Vec<_>>();
        let &[
            label,
            expires,
            observed,
            generation,
            fault,
            expected,
            events,
        ] = fields.as_slice()
        else {
            panic!("invalid expiry fixture")
        };
        let mut transaction = Transaction {
            generation: if generation == "invalid" {
                LockedNativePolicyGeneration::Invalid
            } else {
                LockedNativePolicyGeneration::Safe(
                    NativePolicyGeneration::new(generation.parse().unwrap()).unwrap(),
                )
            },
            fault,
            events: RefCell::new(vec![]),
        };
        let result = observe_locked_enrollment_expiry(
            LockedEnrollmentExpiry {
                token_expires_at: date(expires),
                expiry_observed_at: (observed != "-").then(|| date(observed)),
            },
            EnrollmentCleanupDateMilliseconds::new(NOW).unwrap(),
            &mut transaction,
        );
        let actual = match result {
            Ok(success) => format!(
                "ok:{}:{}",
                success.observed,
                success.server_policy_generation.get()
            ),
            Err(EnrollmentExpiryObservationError::EnrollmentUpdate(())) => "expiry-failed".into(),
            Err(EnrollmentExpiryObservationError::InvalidPolicyGeneration) => "invalid".into(),
            Err(EnrollmentExpiryObservationError::PolicyGenerationExhausted) => "exhausted".into(),
            Err(EnrollmentExpiryObservationError::GenerationUpdate(())) => "advance-failed".into(),
        };
        let trace = transaction.events.into_inner().join(",");
        assert_eq!(
            (actual.as_str(), trace.as_str()),
            (expected, events),
            "{label}"
        );
        println!("{label}\t{actual}\t{trace}");
    }
    println!("native expiry oracle end");
}
