//! Typed composition of local scheduled joining and the exact camera lifecycle driver.

use std::sync::Arc;

use super::openai_camera_batch::OpenaiCameraBatchEffects;
use super::openai_camera_round::{OpenaiCameraLocalRoundState, OpenaiCameraRoundDeparture};
use super::openai_camera_run::OpenaiCameraRunDefinition;
use super::openai_camera_scheduled_driver::{
    OpenaiCameraScheduledDriverError, OpenaiCameraScheduledDriverOutcome,
    drive_openai_camera_scheduled_round, drive_openai_camera_scheduled_round_with_departures,
};
use super::openai_camera_scheduled_join::{
    OpenaiCameraScheduledJoinError, OpenaiCameraScheduledLifecycleJoin,
    run_openai_camera_scheduled_joined,
};

/// Preserve both join custody failures and the exact shared lifecycle result.
pub type OpenaiCameraScheduledCompositionResult<E> = Result<
    Arc<Result<OpenaiCameraScheduledDriverOutcome, OpenaiCameraScheduledDriverError<E>>>,
    OpenaiCameraScheduledJoinError,
>;

/// Join an active local promise or run exactly one scheduled lifecycle driver.
pub fn run_openai_camera_scheduled_composition<E>(
    join: &OpenaiCameraScheduledLifecycleJoin<E::Error>,
    local: &mut OpenaiCameraLocalRoundState,
    definitions: &[OpenaiCameraRunDefinition],
    departures: &[OpenaiCameraRoundDeparture],
    inference_key: &str,
    effects: &mut E,
) -> OpenaiCameraScheduledCompositionResult<E::Error>
where
    E: OpenaiCameraBatchEffects,
{
    run_openai_camera_scheduled_joined(join, || {
        drive_openai_camera_scheduled_round(local, definitions, departures, inference_key, effects)
    })
}

/// Join first, then defer departure projection until the sole driver owns a durable slot.
pub fn run_openai_camera_scheduled_composition_with_departures<E, D>(
    join: &OpenaiCameraScheduledLifecycleJoin<E::Error>,
    local: &mut OpenaiCameraLocalRoundState,
    definitions: &[OpenaiCameraRunDefinition],
    inference_key: &str,
    effects: &mut E,
    departures: D,
) -> OpenaiCameraScheduledCompositionResult<E::Error>
where
    E: OpenaiCameraBatchEffects,
    D: FnOnce(&mut E) -> Result<Vec<OpenaiCameraRoundDeparture>, E::Error>,
{
    run_openai_camera_scheduled_joined(join, || {
        drive_openai_camera_scheduled_round_with_departures(
            local,
            definitions,
            inference_key,
            effects,
            departures,
        )
    })
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::super::openai_camera_batch::{
        OpenaiCameraBatchDefinition, OpenaiCameraOrderedPreparation,
    };
    use super::super::openai_camera_lane::OpenaiCameraLaneImageResult;
    use super::super::openai_camera_round::{
        OpenaiCameraClassification, OpenaiCameraRoundEffects, OpenaiCameraRoundState,
        OpenaiCameraScheduledRoundStart, start_openai_camera_scheduled_round,
    };
    use super::*;

    const BASE: i64 = 1_798_192_800_000;
    const PIPELINE_SOURCE: &str = include_str!("../../../server/lib/openaiCameraPipeline.ts");

    /// Keep all scheduled driver effects deterministic and in memory.
    struct FakeEffects {
        begin_calls: usize,
        claims: VecDeque<
            Result<Option<OpenaiCameraRoundState<OpenaiCameraLaneImageResult>>, &'static str>,
        >,
        clocks: VecDeque<i64>,
        provider_calls: AtomicUsize,
    }

    impl FakeEffects {
        /// Construct one fake from explicit clock reads and durable claims.
        fn new(
            clocks: impl IntoIterator<Item = i64>,
            claims: impl IntoIterator<
                Item = Result<
                    Option<OpenaiCameraRoundState<OpenaiCameraLaneImageResult>>,
                    &'static str,
                >,
            >,
        ) -> Self {
            Self {
                begin_calls: 0,
                claims: claims.into_iter().collect(),
                clocks: clocks.into_iter().collect(),
                provider_calls: AtomicUsize::new(0),
            }
        }
    }

    impl OpenaiCameraRoundEffects for FakeEffects {
        type Error = &'static str;
        type Image = ();
        type Result = OpenaiCameraLaneImageResult;

        /// Return only the source-ordered clock reads configured by the test.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            self.clocks
                .pop_front()
                .expect("test configures every scheduled clock read")
        }

        /// Count and return the next inert durable slot claim.
        fn begin_round(
            &mut self,
            _slot_ms: i64,
        ) -> Result<Option<OpenaiCameraRoundState<Self::Result>>, Self::Error> {
            self.begin_calls += 1;
            self.claims
                .pop_front()
                .expect("test configures every durable claim")
        }

        /// Keep the composed lifecycle active unless its source admission skips.
        fn is_aborted(&self) -> bool {
            false
        }

        /// Reject unexpected persistence beyond the narrow admission fixtures.
        fn save_state(
            &mut self,
            _state: &OpenaiCameraRoundState<Self::Result>,
        ) -> Result<(), Self::Error> {
            panic!("admission fixtures must not persist")
        }

        /// Count and reject any unexpected paid provider attempt.
        fn classify(
            &mut self,
            _images: &[Self::Image],
        ) -> Result<Vec<OpenaiCameraClassification<Self::Result>>, Self::Error> {
            self.provider_calls.fetch_add(1, Ordering::SeqCst);
            panic!("admission fixtures must not classify")
        }
    }

    impl OpenaiCameraBatchEffects for FakeEffects {
        /// Count and reject any unexpected frame preparation attempt.
        fn prepare_concurrently(
            &mut self,
            _definitions: &[OpenaiCameraBatchDefinition],
        ) -> Vec<OpenaiCameraOrderedPreparation<Self::Image>> {
            self.provider_calls.fetch_add(1, Ordering::SeqCst);
            panic!("admission fixtures must not prepare")
        }
    }

    /// Bind promise joining before admission and exact admission ordering to current TS.
    #[test]
    fn source_contract_joins_before_clock_and_durable_claim() {
        let join_guard = PIPELINE_SOURCE
            .find("if (this.inProgress)")
            .expect("pipeline retains its local promise guard");
        let shared_return = PIPELINE_SOURCE
            .find("return this.inProgress")
            .expect("pipeline returns the shared promise");
        let scheduled_assignment = PIPELINE_SOURCE
            .find("this.inProgress = this.runScheduledRound().finally(() =>")
            .expect("pipeline assigns one scheduled lifecycle promise");
        let slot = PIPELINE_SOURCE
            .find("const slot = getOpenaiCameraSlot(this.now())")
            .expect("scheduled lifecycle retains the slot clock");
        let off_tick = PIPELINE_SOURCE
            .find("if (this.now() - slot > 30_000)")
            .expect("scheduled lifecycle retains its start window");
        let claim = PIPELINE_SOURCE
            .find("await this.options.store.beginRound(slot)")
            .expect("scheduled lifecycle retains its durable claim");

        assert!(join_guard < shared_return);
        assert!(shared_return < scheduled_assignment);
        assert!(scheduled_assignment < slot);
        assert!(slot < off_tick);
        assert!(off_tick < claim);
    }

    /// Preserve the off-tick skip and release custody for the next exact slot.
    #[test]
    fn off_tick_skips_claim_then_next_generation_can_claim() {
        let join = OpenaiCameraScheduledLifecycleJoin::new();
        let mut local = OpenaiCameraLocalRoundState::idle();
        let mut off_tick = FakeEffects::new([BASE, BASE + 30_001], []);

        let first = run_openai_camera_scheduled_composition(
            &join,
            &mut local,
            &[],
            &[],
            "model:prompt",
            &mut off_tick,
        )
        .unwrap();
        assert_eq!(
            *first,
            Ok(OpenaiCameraScheduledDriverOutcome::SkippedOffTick)
        );
        assert_eq!(off_tick.begin_calls, 0);
        assert_eq!(off_tick.provider_calls.load(Ordering::SeqCst), 0);

        let mut claimed = FakeEffects::new([BASE, BASE], [Ok(None)]);
        let second = run_openai_camera_scheduled_composition(
            &join,
            &mut local,
            &[],
            &[],
            "model:prompt",
            &mut claimed,
        )
        .unwrap();
        assert_eq!(
            *second,
            Ok(OpenaiCameraScheduledDriverOutcome::SkippedClaimedSlot)
        );
        assert_eq!(claimed.begin_calls, 1);
        assert_eq!(claimed.provider_calls.load(Ordering::SeqCst), 0);
    }

    /// Preserve an existing exact owner without starting another effect or paid attempt.
    #[test]
    fn existing_driver_owner_coalesces_without_effects() {
        let join = OpenaiCameraScheduledLifecycleJoin::new();
        let mut local = OpenaiCameraLocalRoundState::idle();
        let mut owner_effects = FakeEffects::new(
            [BASE, BASE, BASE],
            [Ok(Some(OpenaiCameraRoundState::default()))],
        );
        let OpenaiCameraScheduledRoundStart::Running(owner) =
            start_openai_camera_scheduled_round(&mut local, &mut owner_effects).unwrap()
        else {
            panic!("fixture must retain one exact local owner")
        };
        let mut follower_effects = FakeEffects::new([], []);

        let shared = run_openai_camera_scheduled_composition(
            &join,
            &mut local,
            &[],
            &[],
            "model:prompt",
            &mut follower_effects,
        )
        .unwrap();
        assert_eq!(*shared, Ok(OpenaiCameraScheduledDriverOutcome::Coalesced));
        assert_eq!(follower_effects.begin_calls, 0);
        assert_eq!(follower_effects.provider_calls.load(Ordering::SeqCst), 0);

        owner.release(&mut local);
    }
}
