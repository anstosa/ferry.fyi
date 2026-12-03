//! Scheduled OpenAI camera pipeline admission, execution, and local release.

use super::openai_camera_batch::OpenaiCameraBatchEffects;
use super::openai_camera_lane::OpenaiCameraLaneImageResult;
use super::openai_camera_round::{
    OpenaiCameraLocalRoundState, OpenaiCameraRoundDeparture, OpenaiCameraRoundStartError,
    OpenaiCameraRoundState, OpenaiCameraScheduledRoundStart, start_openai_camera_scheduled_round,
};
use super::openai_camera_run::{
    OpenaiCameraRunDefinition, OpenaiCameraRunError, run_openai_camera_round,
};

/// Map process-local sharing and durable slot skips without inventing completion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OpenaiCameraScheduledDriverOutcome {
    Coalesced,
    SkippedOffTick,
    SkippedClaimedSlot,
    Completed(OpenaiCameraRoundState<OpenaiCameraLaneImageResult>),
}

/// Preserve whether scheduled admission or admitted execution rejected.
#[derive(Debug, Eq, PartialEq)]
pub enum OpenaiCameraScheduledDriverError<E> {
    Start(OpenaiCameraRoundStartError<E>),
    Departures(E),
    Run(OpenaiCameraRunError<E>),
}

/// Execute one already-activated scheduled pipeline and always release local custody.
pub fn drive_openai_camera_scheduled_round<E>(
    local: &mut OpenaiCameraLocalRoundState,
    definitions: &[OpenaiCameraRunDefinition],
    departures: &[OpenaiCameraRoundDeparture],
    inference_key: &str,
    effects: &mut E,
) -> Result<OpenaiCameraScheduledDriverOutcome, OpenaiCameraScheduledDriverError<E::Error>>
where
    E: OpenaiCameraBatchEffects,
{
    drive_openai_camera_scheduled_round_with_departures(
        local,
        definitions,
        inference_key,
        effects,
        |_| Ok(departures.to_vec()),
    )
}

/// Read departures only after local, off-tick and durable slot admission succeeds.
pub fn drive_openai_camera_scheduled_round_with_departures<E, D>(
    local: &mut OpenaiCameraLocalRoundState,
    definitions: &[OpenaiCameraRunDefinition],
    inference_key: &str,
    effects: &mut E,
    departures: D,
) -> Result<OpenaiCameraScheduledDriverOutcome, OpenaiCameraScheduledDriverError<E::Error>>
where
    E: OpenaiCameraBatchEffects,
    D: FnOnce(&mut E) -> Result<Vec<OpenaiCameraRoundDeparture>, E::Error>,
{
    let start = start_openai_camera_scheduled_round(local, effects)
        .map_err(OpenaiCameraScheduledDriverError::Start)?;
    let mut running = match start {
        OpenaiCameraScheduledRoundStart::Coalesced => {
            return Ok(OpenaiCameraScheduledDriverOutcome::Coalesced);
        }
        OpenaiCameraScheduledRoundStart::OffTick => {
            return Ok(OpenaiCameraScheduledDriverOutcome::SkippedOffTick);
        }
        OpenaiCameraScheduledRoundStart::ClaimedSlot => {
            return Ok(OpenaiCameraScheduledDriverOutcome::SkippedClaimedSlot);
        }
        OpenaiCameraScheduledRoundStart::Running(running) => running,
    };
    let departures = match departures(effects) {
        Ok(departures) => departures,
        Err(source) => {
            // runtime projection failure still releases the exact local promise owner
            running.release(local);
            return Err(OpenaiCameraScheduledDriverError::Departures(source));
        }
    };
    let result = run_openai_camera_round(
        &mut running,
        definitions,
        &departures,
        inference_key,
        effects,
    );
    // mirror Promise.finally by releasing the exact local owner after either result
    let state = running.release(local);
    // preserve the admitted run error only after local custody is clear
    if let Err(error) = result {
        return Err(OpenaiCameraScheduledDriverError::Run(error));
    }
    Ok(OpenaiCameraScheduledDriverOutcome::Completed(state))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::super::openai_camera_batch::{
        OpenaiCameraBatchDefinition, OpenaiCameraOrderedPreparation,
    };
    use super::super::openai_camera_lane::OpenaiCameraPhysicalLane;
    use super::super::openai_camera_round::{OpenaiCameraClassification, OpenaiCameraRoundEffects};
    use super::*;

    const PIPELINE_SOURCE: &str = include_str!("../../../server/lib/openaiCameraPipeline.ts");
    const RUNTIME_SOURCE: &str = include_str!("../../../server/lib/openaiCameraRuntime.ts");
    const BASE: i64 = 1_798_192_800_000;

    /// Keep only scheduled admission and persistence effects in memory.
    struct FakeEffects {
        aborted: bool,
        claims: VecDeque<
            Result<Option<OpenaiCameraRoundState<OpenaiCameraLaneImageResult>>, &'static str>,
        >,
        clocks: VecDeque<i64>,
        fail_next_save: bool,
        prepare_calls: usize,
        save_calls: usize,
    }

    impl FakeEffects {
        /// Construct one fake with exact configured claim results.
        fn with_claims(
            claims: Vec<
                Result<Option<OpenaiCameraRoundState<OpenaiCameraLaneImageResult>>, &'static str>,
            >,
        ) -> Self {
            Self {
                aborted: false,
                claims: claims.into(),
                clocks: VecDeque::from(vec![BASE; 64]),
                fail_next_save: false,
                prepare_calls: 0,
                save_calls: 0,
            }
        }
    }

    impl OpenaiCameraRoundEffects for FakeEffects {
        type Error = &'static str;
        type Image = ();
        type Result = OpenaiCameraLaneImageResult;

        /// Return one deterministic scheduled or active-fence clock.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            self.clocks.pop_front().unwrap_or(BASE)
        }

        /// Return the next inert durable slot-claim result.
        fn begin_round(
            &mut self,
            _slot_ms: i64,
        ) -> Result<Option<OpenaiCameraRoundState<Self::Result>>, Self::Error> {
            self.claims
                .pop_front()
                .expect("test configures every durable claim")
        }

        /// Expose the typed cancellation fence.
        fn is_aborted(&self) -> bool {
            self.aborted
        }

        /// Count saves and fail only the explicitly configured next call.
        fn save_state(
            &mut self,
            _state: &OpenaiCameraRoundState<Self::Result>,
        ) -> Result<(), Self::Error> {
            self.save_calls += 1;
            // consume one requested store failure exactly once
            if self.fail_next_save {
                self.fail_next_save = false;
                return Err("store unavailable");
            }
            Ok(())
        }

        /// Reject unexpected provider work in lifecycle-only fixtures.
        fn classify(
            &mut self,
            _images: &[Self::Image],
        ) -> Result<Vec<OpenaiCameraClassification<Self::Result>>, Self::Error> {
            panic!("service-window fixtures must not classify")
        }
    }

    impl OpenaiCameraBatchEffects for FakeEffects {
        /// Count and reject unexpected preprocessing outside an eligible plan.
        fn prepare_concurrently(
            &mut self,
            _definitions: &[OpenaiCameraBatchDefinition],
        ) -> Vec<OpenaiCameraOrderedPreparation<Self::Image>> {
            self.prepare_calls += 1;
            panic!("service-window fixtures must not prepare")
        }
    }

    /// Construct one reviewed camera while leaving service admission to departures.
    fn definition() -> OpenaiCameraRunDefinition {
        OpenaiCameraRunDefinition {
            camera_id: "camera".to_owned(),
            marker_id: "camera".to_owned(),
            order: 1,
            physical_lanes: vec![OpenaiCameraPhysicalLane {
                lane_id: "physical".to_owned(),
                section_ids: vec!["section".to_owned()],
            }],
            reviewed: true,
            terminal_id: "terminal".to_owned(),
        }
    }

    /// Bind activation ordering, coalescing, skips, and finally release to current sources.
    #[test]
    fn source_contract_matches_runtime_and_pipeline_lifecycle() {
        let configuration_gate = RUNTIME_SOURCE
            .find("if (!configuration.active)")
            .expect("runtime retains the explicit activation gate");
        let definitions = RUNTIME_SOURCE
            .find("const definitions = getOpenaiCameraDefinitions()")
            .expect("runtime retains post-gate definitions");
        assert!(configuration_gate < definitions);
        assert!(PIPELINE_SOURCE.contains("if (this.inProgress)"));
        assert!(PIPELINE_SOURCE.contains("this.runScheduledRound().finally(() =>"));
        assert!(PIPELINE_SOURCE.contains("if (this.now() - slot > 30_000)"));
        assert!(
            PIPELINE_SOURCE.contains("const state = await this.options.store.beginRound(slot)")
        );
        assert!(PIPELINE_SOURCE.contains("if (!state)"));
    }

    /// Return a completed no-service round and release local custody for the next call.
    #[test]
    fn success_releases_local_owner_and_preserves_service_window_no_work() {
        let mut effects =
            FakeEffects::with_claims(vec![Ok(Some(OpenaiCameraRoundState::default())), Ok(None)]);
        let mut local = OpenaiCameraLocalRoundState::idle();

        let completed = drive_openai_camera_scheduled_round(
            &mut local,
            &[definition()],
            &[],
            "model:prompt",
            &mut effects,
        )
        .unwrap();
        let OpenaiCameraScheduledDriverOutcome::Completed(state) = completed else {
            panic!("first admitted call must complete")
        };
        assert_eq!(state.last_completed_at_ms, Some(BASE));
        assert_eq!(effects.prepare_calls, 0);
        assert_eq!(effects.save_calls, 2);
        assert_eq!(
            drive_openai_camera_scheduled_round(&mut local, &[], &[], "model:prompt", &mut effects,),
            Ok(OpenaiCameraScheduledDriverOutcome::SkippedClaimedSlot)
        );
    }

    /// Release local custody after an admitted run rejects at its first save.
    #[test]
    fn run_error_releases_local_owner_before_returning_failure() {
        let mut effects =
            FakeEffects::with_claims(vec![Ok(Some(OpenaiCameraRoundState::default())), Ok(None)]);
        effects.fail_next_save = true;
        let mut local = OpenaiCameraLocalRoundState::idle();

        assert_eq!(
            drive_openai_camera_scheduled_round(&mut local, &[], &[], "model:prompt", &mut effects,),
            Err(OpenaiCameraScheduledDriverError::Run(
                OpenaiCameraRunError::InitialBatch(
                    super::super::openai_camera_batch::OpenaiCameraBatchError::PersistPreparation(
                        "store unavailable"
                    )
                )
            ))
        );
        assert_eq!(
            drive_openai_camera_scheduled_round(&mut local, &[], &[], "model:prompt", &mut effects,),
            Ok(OpenaiCameraScheduledDriverOutcome::SkippedClaimedSlot)
        );
    }

    /// Preserve coalesced, off-tick, claimed-slot, and start-error mappings.
    #[test]
    fn admission_mappings_release_every_nonrunning_local_reservation() {
        let mut coalesced_effects =
            FakeEffects::with_claims(vec![Ok(Some(OpenaiCameraRoundState::default()))]);
        let mut coalesced_local = OpenaiCameraLocalRoundState::idle();
        let running =
            match start_openai_camera_scheduled_round(&mut coalesced_local, &mut coalesced_effects)
                .unwrap()
            {
                OpenaiCameraScheduledRoundStart::Running(running) => running,
                _ => panic!("fixture must reserve one local owner"),
            };
        assert_eq!(
            drive_openai_camera_scheduled_round(
                &mut coalesced_local,
                &[],
                &[],
                "model:prompt",
                &mut coalesced_effects,
            ),
            Ok(OpenaiCameraScheduledDriverOutcome::Coalesced)
        );
        running.release(&mut coalesced_local);

        let mut off_tick_effects = FakeEffects::with_claims(vec![Ok(None)]);
        off_tick_effects.clocks = VecDeque::from(vec![BASE, BASE + 30_001, BASE, BASE]);
        let mut off_tick_local = OpenaiCameraLocalRoundState::idle();
        assert_eq!(
            drive_openai_camera_scheduled_round(
                &mut off_tick_local,
                &[],
                &[],
                "model:prompt",
                &mut off_tick_effects,
            ),
            Ok(OpenaiCameraScheduledDriverOutcome::SkippedOffTick)
        );
        assert_eq!(
            drive_openai_camera_scheduled_round(
                &mut off_tick_local,
                &[],
                &[],
                "model:prompt",
                &mut off_tick_effects,
            ),
            Ok(OpenaiCameraScheduledDriverOutcome::SkippedClaimedSlot)
        );

        let mut failed_start_effects =
            FakeEffects::with_claims(vec![Err("claim unavailable"), Ok(None)]);
        let mut failed_start_local = OpenaiCameraLocalRoundState::idle();
        assert_eq!(
            drive_openai_camera_scheduled_round(
                &mut failed_start_local,
                &[],
                &[],
                "model:prompt",
                &mut failed_start_effects,
            ),
            Err(OpenaiCameraScheduledDriverError::Start(
                OpenaiCameraRoundStartError::Store("claim unavailable")
            ))
        );
        assert_eq!(
            drive_openai_camera_scheduled_round(
                &mut failed_start_local,
                &[],
                &[],
                "model:prompt",
                &mut failed_start_effects,
            ),
            Ok(OpenaiCameraScheduledDriverOutcome::SkippedClaimedSlot)
        );
    }
}
