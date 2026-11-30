//! Bind camera-page rendering to the same bounded, coalesced frame service as the API.

use super::{
    camera_line_read::CameraLineRead, content_sql, wsf_seed_catalog::SeedCatalog,
    wsf_seed_models::WsfSeedReadyModels,
};
use ferry_application::{
    api::public_content_read::{PublicContent, read_public_content},
    contract::TerminalPoint,
    jobs::public_camera_frame_service::PublicCameraFrameServiceResult,
    ssr::{
        document_cache_fill::EffectiveAdServingBinding,
        document_render::{LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
        snapshot_actual_camera_group::ActualCameraRouteGroup,
        snapshot_actual_camera_services::{ActualCameraRouteEffects, ActualCameraRouteServices},
        snapshot_camera_route_loader::{
            CameraRoutePendingReads, CameraRouteSettlement, load_camera_route_snapshot,
        },
        snapshot_json::AdCampaignCreative,
        snapshot_terminal_projection::HtmlToPlainTextOptions,
    },
};
use std::{
    collections::BTreeMap,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::runtime::Handle;

const GROUP_BUDGET: Duration = Duration::from_millis(6_500);

/// Only canonical camera pages can initiate this anonymous frame/notice group.
pub(super) fn load(
    request: SnapshotLoad<'_>,
    ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    models: WsfSeedReadyModels<'_>,
    docks: &BTreeMap<String, TerminalPoint>,
    runtime: &Handle,
    frames: Arc<CameraLineRead>,
    content: Arc<content_sql::Database>,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let (send, receive) = mpsc::sync_channel(2);
    let effects = Sources {
        authority: models.bulletin_authority.clone(),
        runtime,
        frames,
        content,
        send,
        receive,
    };
    load_camera_route_snapshot(
        request,
        ad,
        &ActualCameraRouteServices::new(models.terminals, docks, effects),
    )
}

enum Child {
    Frames(Option<PublicCameraFrameServiceResult>),
    Notices(Option<PublicContent>),
}

struct Sources<'a> {
    authority: SeedCatalog,
    runtime: &'a Handle,
    frames: Arc<CameraLineRead>,
    content: Arc<content_sql::Database>,
    send: mpsc::SyncSender<Child>,
    receive: mpsc::Receiver<Child>,
}

impl ActualCameraRouteEffects for Sources<'_> {
    type Authority = SeedCatalog;
    type FramesRead = ();
    type NoticesRead = ();
    type FailedDrain = ();
    type Error = ();

    /// Retain only the model normalizer after exact canonical route admission.
    fn terminal_authority(&self) -> Result<SeedCatalog, ()> {
        Ok(self.authority.clone())
    }

    /// Transfer the actual ordered camera occurrences to an independent tracker task.
    fn start_camera_frames(&self, ids: Vec<String>) {
        let owner = Arc::clone(&self.frames);
        let send = self.send.clone();
        self.runtime.spawn(async move {
            let result = owner.frames_for_document(&ids).await;
            let _ = send.send(Child::Frames(result));
        });
    }

    /// Start one public notice operation without waiting for camera headers.
    fn start_notices(&self) {
        let owner = Arc::clone(&self.content);
        let send = self.send.clone();
        self.runtime.spawn(async move {
            let result = read_public_content(&mut owner.effects()).await.ok();
            let _ = send.send(Child::Notices(result));
        });
    }

    /// Observe either source rejection first without cancelling another reader's HEAD generation.
    fn settle(
        &self,
        _pending: CameraRoutePendingReads<(), ()>,
    ) -> CameraRouteSettlement<ActualCameraRouteGroup, ()> {
        let until = Instant::now() + GROUP_BUDGET;
        let mut frames = None;
        let mut notices = None;
        // expect exactly one retained observation from each independently started source
        for _ in 0..2 {
            let child = self
                .receive
                .recv_timeout(until.saturating_duration_since(Instant::now()));
            match child {
                Ok(Child::Frames(Some(value))) if frames.is_none() => frames = Some(value),
                Ok(Child::Notices(Some(value))) if notices.is_none() => notices = Some(value),
                _ => return CameraRouteSettlement::Failed(()),
            }
        }
        match (frames, notices) {
            (Some(frames), Some(notices)) => {
                CameraRouteSettlement::Complete(ActualCameraRouteGroup { frames, notices })
            }
            _ => CameraRouteSettlement::Failed(()),
        }
    }

    /// The async transport continues under its bounded source owner after a sibling rejection.
    fn retain_failed_group(&self, (): ()) {}

    /// Use the same bounded no-wrap converter as other directional documents.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, ()> {
        if options.wordwrap {
            return Err(());
        }
        ferry_application::format_public_wsf_html(html, options.preserve_newlines).map_err(|_| ())
    }
}
