//! read only configured public camera statuses from exact cache snapshots

use std::collections::BTreeMap;
use std::sync::Arc;

use super::camera_line_detection_refresh::{
    CameraLineDetectionCacheState, CameraLineDetectionCompletionReceipt,
    CameraLineDetectionPublication, CameraLineDetectionSnapshotJoin,
};
use super::javascript_object_key_order::javascript_object_key_order;
use crate::{
    api::camera_line_detection::{
        CameraLineDetectionReadOutcome, CameraLineDetectionStatusWireOrder,
        select_public_line_detection_camera_ids,
    },
    contract::{CameraLineDetectionResponse, CameraLineDetectionStatus},
};

/// Supply only a request clock and real configured empty-status projection.
pub trait PublicCameraLineDetectionCachePort {
    /// Read the source wall clock separately for each selected camera.
    fn now_ms(&mut self) -> i64;

    /// Build a never-cached status with real configured areas, image and review state.
    fn configured_empty_status(
        &mut self,
        camera_id: &str,
        checked_at: i64,
    ) -> CameraLineDetectionStatus;
}

enum PublicCameraLineDetectionSlot {
    Ready {
        status: Arc<CameraLineDetectionStatus>,
    },
    Waiting {
        join: CameraLineDetectionSnapshotJoin<CameraLineDetectionStatus>,
    },
}

/// Retain exact state-bound waiters without any cache-write or provider authority.
#[must_use = "pending public cache reads retain exact join custody"]
pub struct PendingPublicCameraLineDetectionCacheRead {
    slots: Option<Vec<PublicCameraLineDetectionSlot>>,
}

/// Return immediate invalid/cached results separately from true pending joins.
pub enum PublicCameraLineDetectionCacheReadStart {
    Ready(CameraLineDetectionReadOutcome),
    Pending(PendingPublicCameraLineDetectionCacheRead),
}

/// Report one exact publication or abandonment observation.
pub enum PublicCameraLineDetectionCacheObservation {
    Pending,
    Completed(CameraLineDetectionReadOutcome),
    Failed(CameraLineDetectionReadOutcome),
    Rejected,
    NotPending,
}

/// Select ids, snapshot cached statuses and retain exact in-flight joins.
pub fn begin_public_camera_line_detection_cache_read<P: PublicCameraLineDetectionCachePort>(
    requested_camera_ids: &[String],
    configured_camera_ids: &[String],
    cache: &CameraLineDetectionCacheState<CameraLineDetectionStatus>,
    port: &mut P,
) -> PublicCameraLineDetectionCacheReadStart {
    let selection =
        select_public_line_detection_camera_ids(requested_camera_ids, configured_camera_ids);
    // invalid ids return before clocks, cache inspection or any other effect
    if !selection.invalid_camera_ids.is_empty() {
        return PublicCameraLineDetectionCacheReadStart::Ready(
            CameraLineDetectionReadOutcome::InvalidCameraIds(selection.invalid_camera_ids),
        );
    }
    let mut slots = Vec::with_capacity(selection.camera_ids.len());
    // source Promise.all starts every cached-only camera read before awaiting joins
    for camera_id in selection.camera_ids {
        let now_ms = port.now_ms();
        // in-flight promise identity always precedes cached-only status lookup
        if let Some(join) = cache.join_snapshot(&camera_id) {
            slots.push(PublicCameraLineDetectionSlot::Waiting { join });
            continue;
        }
        let status = match cache.status_snapshot(&camera_id) {
            Some(status) => public_status_snapshot(status),
            None => public_status_snapshot(Arc::new(
                port.configured_empty_status(&camera_id, now_ms.div_euclid(1_000)),
            )),
        };
        slots.push(PublicCameraLineDetectionSlot::Ready { status });
    }
    // an all-ready cached-only read resolves synchronously without manufacturing a join
    if slots
        .iter()
        .all(|slot| matches!(slot, PublicCameraLineDetectionSlot::Ready { .. }))
    {
        return PublicCameraLineDetectionCacheReadStart::Ready(completed_outcome(slots));
    }
    PublicCameraLineDetectionCacheReadStart::Pending(PendingPublicCameraLineDetectionCacheRead {
        slots: Some(slots),
    })
}

impl PendingPublicCameraLineDetectionCacheRead {
    /// Observe one borrowed exact publication while preserving foreign publication custody.
    pub fn observe_publication(
        &mut self,
        publication: &CameraLineDetectionPublication<CameraLineDetectionStatus>,
    ) -> PublicCameraLineDetectionCacheObservation {
        let Some(slots) = self.slots.as_mut() else {
            return PublicCameraLineDetectionCacheObservation::NotPending;
        };
        let mut matched = false;
        // only the exact state-bound waiter may clone this immutable publication snapshot
        for slot in slots.iter_mut() {
            let PublicCameraLineDetectionSlot::Waiting { join, .. } = slot else {
                continue;
            };
            let Some(status) = join.observe(publication) else {
                continue;
            };
            *slot = PublicCameraLineDetectionSlot::Ready {
                status: public_status_snapshot(status),
            };
            matched = true;
            break;
        }
        // foreign publications do not consume either the waiter or publication snapshot
        if !matched {
            return PublicCameraLineDetectionCacheObservation::Rejected;
        }
        self.complete_if_ready()
    }

    /// Observe exact abandonment without returning latest cache state or starting replacement work.
    pub fn observe_abandoned(
        &mut self,
        receipt: &CameraLineDetectionCompletionReceipt,
    ) -> PublicCameraLineDetectionCacheObservation {
        let Some(slots) = self.slots.as_ref() else {
            return PublicCameraLineDetectionCacheObservation::NotPending;
        };
        let matched = slots.iter().any(|slot| match slot {
            PublicCameraLineDetectionSlot::Waiting { join, .. } => join.observe_abandoned(receipt),
            PublicCameraLineDetectionSlot::Ready { .. } => false,
        });
        // unrelated abandonment proof preserves all exact waiters
        if !matched {
            return PublicCameraLineDetectionCacheObservation::Rejected;
        }
        self.slots = None;
        PublicCameraLineDetectionCacheObservation::Failed(CameraLineDetectionReadOutcome::Failed)
    }

    /// Complete only after every exact waiter has supplied its own publication snapshot.
    fn complete_if_ready(&mut self) -> PublicCameraLineDetectionCacheObservation {
        let Some(slots) = self.slots.as_ref() else {
            return PublicCameraLineDetectionCacheObservation::NotPending;
        };
        // unresolved sibling cameras retain the whole Promise.all response
        if slots
            .iter()
            .any(|slot| matches!(slot, PublicCameraLineDetectionSlot::Waiting { .. }))
        {
            return PublicCameraLineDetectionCacheObservation::Pending;
        }
        let slots = self
            .slots
            .take()
            .expect("ready public camera slots retain response custody");
        PublicCameraLineDetectionCacheObservation::Completed(completed_outcome(slots))
    }
}

/// Defensively remove QA detections without cloning their potentially large payload.
fn public_status_snapshot(
    status: Arc<CameraLineDetectionStatus>,
) -> Arc<CameraLineDetectionStatus> {
    // already-sanitized actor/cache snapshots remain zero-copy across public waiters
    if status.detections.is_none() {
        return status;
    }
    Arc::new(CameraLineDetectionStatus {
        area_states: status.area_states.clone(),
        camera_id: status.camera_id.clone(),
        detections: None,
        image_url: status.image_url.clone(),
        reviewed: status.reviewed,
        checked_at: status.checked_at,
        error: status.error.clone(),
    })
}

/// Consume ready immutable slots into the canonical public response map.
fn response_from_slots(slots: Vec<PublicCameraLineDetectionSlot>) -> CameraLineDetectionResponse {
    let mut response = BTreeMap::new();
    // selection already deduplicated ids, so every ready slot inserts exactly once
    for slot in slots {
        let PublicCameraLineDetectionSlot::Ready { status } = slot else {
            unreachable!("response construction requires every exact join to settle");
        };
        response.insert(status.camera_id.clone(), Arc::unwrap_or_clone(status));
    }
    response
}

/// Preserve Object.fromEntries insertion and ECMAScript numeric-key enumeration order.
fn completed_outcome(slots: Vec<PublicCameraLineDetectionSlot>) -> CameraLineDetectionReadOutcome {
    let source_order = slots
        .iter()
        .map(|slot| {
            // only ready slots can contribute public Object.fromEntries keys
            match slot {
                PublicCameraLineDetectionSlot::Ready { status } => status.camera_id.clone(),
                PublicCameraLineDetectionSlot::Waiting { .. } => {
                    unreachable!("completed public camera response cannot retain a waiter")
                }
            }
        })
        .collect::<Vec<_>>();
    let status_wire_orders = slots
        .iter()
        .map(|slot| {
            // source failures and configured cache misses share getEmptyStatus order
            let PublicCameraLineDetectionSlot::Ready { status } = slot else {
                unreachable!("completed public camera response cannot retain a waiter")
            };
            let order = if status.error.is_some() {
                CameraLineDetectionStatusWireOrder::EmptyOrFailed
            } else {
                CameraLineDetectionStatusWireOrder::CachedSuccess
            };
            (status.camera_id.clone(), order)
        })
        .collect();
    CameraLineDetectionReadOutcome::Completed {
        detections: response_from_slots(slots),
        ordered_camera_ids: javascript_object_key_order(&source_order),
        status_wire_orders,
    }
}

#[cfg(test)]
#[path = "public_camera_line_detection_cache_tests.rs"]
mod tests;
