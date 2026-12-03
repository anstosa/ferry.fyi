// these integrated cases join the accepted status bridge fixture in private compiler scratch
use crate::persistence::{
    supporter_preference_application::{
        PreferenceUpdate, SUPPORTER_PREFERENCE_UPDATE_SQL, SupporterPreferenceFailure,
        SupporterPreferenceTransaction, set_supporter_ads_enabled,
    },
    supporter_preference_read_write_bridge::SupporterPreferenceDataWrite,
};

struct PreferenceFixtureTransaction {
    evidence: Arc<Mutex<Evidence>>,
    fail_commit: bool,
}

impl PreferenceFixtureTransaction {
    /// Record each mutation boundary on the same evidence stream as actual admission/status.
    fn step(&self, step: &'static str) {
        self.evidence
            .lock()
            .expect("evidence poisoned")
            .events
            .push(step.into());
    }
}

impl SupporterPreferenceTransaction for PreferenceFixtureTransaction {
    type Error = &'static str;

    /// Supply one currently locked preference different from the requested true value.
    async fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> Result<Option<RuntimeCustomer>, Self::Error> {
        self.step("preference:lock");
        assert_eq!(sql, ACCOUNT_BILLING_CUSTOMER_LOCK_SQL);
        assert_eq!(subject, SUBJECT);
        Ok(Some(RuntimeCustomer {
            id: CUSTOMER_ID.into(),
            ads_enabled: false,
            generation: 9_007_199_254_740_992,
        }))
    }

    /// Provide the exact independent model timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        self.step("preference:model-clock");
        321
    }

    /// Validate the actual dirty prepared statement and every bound field.
    async fn update(
        &mut self,
        sql: &'static str,
        bind: PreferenceUpdate,
    ) -> Result<(), Self::Error> {
        self.step("preference:update");
        assert_eq!(sql, SUPPORTER_PREFERENCE_UPDATE_SQL);
        assert_eq!(
            bind,
            PreferenceUpdate {
                ads_enabled: true,
                customer_id: CUSTOMER_ID.into(),
                generation: 9_007_199_254_740_993,
                updated_at_millis: 321,
            }
        );
        Ok(())
    }

    /// Complete or reject the one original transaction without automatic replay.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.step("preference:commit");
        // inject commit uncertainty only for the failed transaction fixture
        if self.fail_commit {
            return Err("preference commit unknown");
        }
        Ok(())
    }

    /// Retire the original ambiguous connection before returning the typed failure.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.step("preference:discard-commit");
        Ok(())
    }

    /// No callback failure is injected in the fixture.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected rollback")
    }

    /// No rollback is attempted after a failed commit.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected rollback retirement")
    }
}

impl SupporterPreferenceDataWrite for StatusData {
    type Transaction = PreferenceFixtureTransaction;

    /// Open the actual independent source mutation after the first retained admission.
    async fn begin_preference(&mut self) -> Result<Self::Transaction, Self::Error> {
        self.event("preference:begin");
        Ok(PreferenceFixtureTransaction {
            evidence: Arc::clone(&self.evidence),
            // reuse the shared fixture fault flag for the failed preference commit case
            // no policy read occurs in that case because the source returns before status refresh
            fail_commit: self.policy_failure,
        })
    }
}

/// The actual source mutation uses the retained admission before and after one dirty write.
#[test]
fn actual_preference_bridge_commits_between_two_real_admissions() {
    let (mut bridge, evidence) = bridge(AdmissionMode::Allow, false);
    let status = run(set_supporter_ads_enabled(&mut bridge, SUBJECT, 1.5, true)).unwrap();
    assert!(status.ads_enabled);
    assert_eq!(status.app_user_id, CUSTOMER_ID);
    let evidence = evidence.lock().expect("evidence poisoned");
    assert_eq!(evidence.retained.len(), 2);
    let pre = evidence
        .events
        .iter()
        .position(|event| event == "preference:begin")
        .unwrap();
    assert_eq!(evidence.events[pre - 1], "retain");
    assert_eq!(
        &evidence.events[pre..pre + 7],
        [
            "preference:begin",
            "preference:lock",
            "preference:model-clock",
            "preference:update",
            "preference:commit",
            "begin",
            "digest",
        ]
    );
    assert_eq!(
        evidence
            .events
            .iter()
            .filter(|event| *event == "preference:update")
            .count(),
        1
    );
    assert_eq!(
        evidence
            .events
            .iter()
            .filter(|event| *event == "runtime:policy")
            .count(),
        1
    );
}

/// An ambiguous preference commit retains the precise driver error and never starts refresh.
#[test]
fn actual_preference_bridge_retains_commit_uncertainty_without_refresh() {
    let (mut bridge, evidence) = bridge(AdmissionMode::Allow, true);
    let failure = run(set_supporter_ads_enabled(&mut bridge, SUBJECT, 1.5, true)).unwrap_err();
    assert_eq!(
        failure,
        SupporterPreferenceFailure::Commit {
            error: SupporterStatusReadBridgeError::Runtime("preference commit unknown"),
            retirement: Ok(()),
        }
    );
    let evidence = evidence.lock().expect("evidence poisoned");
    assert_eq!(evidence.retained.len(), 1);
    assert_eq!(
        &evidence.events[evidence.events.len() - 2..],
        ["preference:commit", "preference:discard-commit"]
    );
    assert!(
        !evidence
            .events
            .iter()
            .any(|event| event == "runtime:policy")
    );
}

/// An unauthorized original admission makes no preference transaction available.
#[test]
fn actual_preference_bridge_stale_admission_stops_before_mutation() {
    let (mut bridge, evidence) = bridge(AdmissionMode::Deny, false);
    let failure = run(set_supporter_ads_enabled(&mut bridge, SUBJECT, 1.5, true)).unwrap_err();
    assert_eq!(
        failure,
        SupporterPreferenceFailure::Admission(CustomerAdmissionError::Unauthorized)
    );
    let evidence = evidence.lock().expect("evidence poisoned");
    assert_eq!(evidence.retained.len(), 1);
    assert!(
        !evidence
            .events
            .iter()
            .any(|event| event.starts_with("preference:"))
    );
}
