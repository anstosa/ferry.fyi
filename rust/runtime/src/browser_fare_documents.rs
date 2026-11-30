//! Load canonical terminal and mate fare documents from the actual retained owners.

use super::{
    content_sql, fare_http, terminal_actor::TerminalActor, wsf_seed_catalog::SeedCatalog,
    wsf_seed_models::WsfSeedReadyModels,
};
use ferry_application::{
    api::{
        public_content_read::{PublicContent, read_public_content},
        public_fare_catalog_service::EnrichedPublicFareCatalog,
    },
    contract::{FareTripRequest, TerminalPoint},
    jobs::forecast_public_named_zone::{
        PublicForecastNamedZones, ReviewedPublicForecastNamedZones,
    },
    ssr::{
        document_admission::PublicDocumentPlan,
        document_cache_fill::EffectiveAdServingBinding,
        document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
        snapshot_actual_fare_services::{
            ActualDirectionalFareEffects, ActualDirectionalFareServices,
        },
        snapshot_directional_fare_loader::load_directional_fare_snapshot,
        snapshot_json::AdCampaignCreative,
        snapshot_terminal_projection::HtmlToPlainTextOptions,
    },
};
use std::{
    collections::BTreeMap,
    sync::{Arc, mpsc},
    time::Duration,
};
use tokio::runtime::Handle;

const DOCUMENT_BUDGET: Duration = Duration::from_secs(4);
const FARE_BUDGET: Duration = Duration::from_secs(3);
const NOTICE_BUDGET: Duration = Duration::from_millis(800);

/// select only directional fare routes backed by the exact fare snapshot loader
pub(super) fn supports(id: &str) -> bool {
    matches!(id, "terminal-fares" | "mate-fares")
}

pub(super) struct Request {
    plan: PublicDocumentPlan,
    canonical_url: String,
    clock: u64,
    ad: Option<(Option<AdCampaignCreative>, String)>,
    content: Arc<content_sql::Database>,
    fares: fare_http::Snapshot,
    http_runtime: Handle,
}

impl Request {
    /// send one owned admitted request to the terminal actor's current model revision
    pub(super) fn load(
        request: SnapshotLoad<'_>,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
        runtime: &Handle,
        actor: &Arc<TerminalActor>,
        content: &Arc<content_sql::Database>,
        fares: fare_http::Snapshot,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        let DocumentLoad::Public(plan) = request.selected else {
            return Err(SnapshotLoadFailure::Integrity);
        };
        // preserve the cache-selected binding across the owned actor handoff
        if ad.as_ref().map(|value| value.canonical) != plan.ad_placement_binding.as_ref() {
            return Err(SnapshotLoadFailure::Integrity);
        }
        let request = Self {
            plan: PublicDocumentPlan {
                matched: plan.matched.clone(),
                host: plan.host,
                ad_placement_binding: plan.ad_placement_binding.clone(),
            },
            canonical_url: request.canonical_url.to_owned(),
            clock: request.rendered_at_ms,
            ad: ad.map(|value| (value.creative.cloned(), value.fingerprint.to_owned())),
            content: Arc::clone(content),
            fares,
            http_runtime: runtime.clone(),
        };
        let (send, receive) = mpsc::sync_channel(1);
        let actor = Arc::clone(actor);
        let task = runtime.spawn(async move {
            let _ = send.send(actor.browser_fare_document(request).await);
        });
        match receive.recv_timeout(DOCUMENT_BUDGET) {
            Ok(result) => result,
            Err(_) => {
                task.abort();
                Err(SnapshotLoadFailure::Unavailable)
            }
        }
    }

    /// run the actual typed fare snapshot producer on the model-owning actor lane
    pub(super) fn project(
        self,
        models: WsfSeedReadyModels<'_>,
        docks: &BTreeMap<String, TerminalPoint>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        let request = SnapshotLoad {
            selected: DocumentLoad::Public(&self.plan),
            canonical_url: &self.canonical_url,
            rendered_at_ms: self.clock,
        };
        let selected = self
            .ad
            .as_ref()
            .zip(self.plan.ad_placement_binding.as_ref())
            .map(
                |((creative, fingerprint), canonical)| EffectiveAdServingBinding {
                    canonical,
                    creative: creative.as_ref(),
                    fingerprint,
                },
            );
        let services = ActualDirectionalFareServices::new(
            models.terminals,
            docks,
            FareSources {
                authority: models.bulletin_authority.clone(),
                content: self.content,
                fares: self.fares,
                runtime: self.http_runtime,
            },
        );
        load_directional_fare_snapshot(request, selected, &services)
    }
}

struct FareSources {
    authority: SeedCatalog,
    content: Arc<content_sql::Database>,
    fares: fare_http::Snapshot,
    runtime: Handle,
}

impl FareSources {
    /// settle one retained asynchronous fare operation behind the synchronous loader port
    fn fare(&self, request: Arc<FareTripRequest>) -> Result<EnrichedPublicFareCatalog, ()> {
        let (send, receive) = mpsc::sync_channel(1);
        let fares = self.fares.clone();
        let task = self.runtime.spawn(async move {
            let _ = send.send(fares.read_enriched_catalog(request).await);
        });
        match receive.recv_timeout(FARE_BUDGET) {
            Ok(result) => result,
            Err(_) => {
                task.abort();
                Err(())
            }
        }
    }

    /// settle public notices only after the typed fare loader accepts its fare result
    fn notices(&self) -> Result<PublicContent, ()> {
        let (send, receive) = mpsc::sync_channel(1);
        let content = Arc::clone(&self.content);
        let task = self.runtime.spawn(async move {
            let _ = send.send(
                read_public_content(&mut content.effects())
                    .await
                    .map_err(|_| ()),
            );
        });
        match receive.recv_timeout(NOTICE_BUDGET) {
            Ok(result) => result,
            Err(_) => {
                task.abort();
                Err(())
            }
        }
    }
}

impl ActualDirectionalFareEffects for FareSources {
    type Authority = SeedCatalog;
    type Error = ();

    /// mint the current actor-owned bulletin normalization authority after admission
    fn terminal_authority(&self) -> Result<Self::Authority, Self::Error> {
        Ok(self.authority.clone())
    }

    /// run the existing enriched fare owner without adding another cache policy
    fn read_enriched_catalog(
        &self,
        request: Arc<FareTripRequest>,
    ) -> Result<EnrichedPublicFareCatalog, Self::Error> {
        self.fare(request)
    }

    /// read the physical content owner only after the fare result becomes publishable
    fn read_notices(&self) -> Result<PublicContent, Self::Error> {
        self.notices()
    }

    /// project the original server's Pacific source offset at the held provider instant
    fn fare_source_offset_minutes(&self, millis: i64) -> Result<i32, Self::Error> {
        ReviewedPublicForecastNamedZones
            .offset_seconds("America/Los_Angeles", millis)
            .ok()
            .flatten()
            .map(|seconds| seconds / 60)
            .ok_or(())
    }

    /// convert only the reviewed no-wrap terminal source format
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, Self::Error> {
        if options.wordwrap {
            return Err(());
        }
        ferry_application::format_public_wsf_html(html, options.preserve_newlines).map_err(|_| ())
    }
}
