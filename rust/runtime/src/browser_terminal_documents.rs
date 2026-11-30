//! Load canonical terminal details and alerts from their actual retained owners.

use super::{
    content_sql, historical_schedule, historical_schedule_sql, terminal_actor::TerminalActor,
    wsf_seed_catalog::SeedCatalog, wsf_seed_models::WsfSeedReadyModels,
};
use ferry_application::{
    api::{
        public_content_read::{PublicContent, read_public_content},
        public_schedule_service::{
            PublicScheduleInput, PublicScheduleService, PublicScheduleServiceResult,
        },
        wsf_public_schedule_read::{WsfPublicScheduleRead, WsfPublicScheduleReadClock},
    },
    contract::{TerminalPoint, WsfStatus},
    jobs::{
        wsf_public_schedule_cache::WsfPublicScheduleCache,
        wsf_public_schedule_record::WsfPublicScheduleRecord,
        wsf_vessel_model_cache::WsfVesselModelCacheRead,
    },
    ssr::{
        canonical_resolver::{CanonicalTerminalRow, CanonicalTerminalStore},
        document_admission::PublicDocumentPlan,
        document_cache_fill::EffectiveAdServingBinding,
        document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
        snapshot_actual_directional_schedule_group::ActualDirectionalScheduleGroup,
        snapshot_actual_directional_services::{
            ActualDirectionalScheduleEffects, ActualDirectionalScheduleServices,
            OwnedPassiveScheduleRequest,
        },
        snapshot_actual_route_map_schedule::with_actual_route_map_schedule,
        snapshot_actual_today::{
            ActualTodayGroup, ActualTodayScheduleRequest, ActualTodaySnapshotServices,
            ActualTodaySourceEffects,
        },
        snapshot_directional_alert_loader::load_directional_alert_snapshot,
        snapshot_directional_live_terminal_read::DirectionalLiveTerminalRead,
        snapshot_directional_schedule_loader::{
            DirectionalSchedulePendingReads, DirectionalScheduleReadPlan,
            DirectionalScheduleRequest, DirectionalScheduleSettlement,
            load_directional_schedule_snapshot, plan_directional_schedule_read,
        },
        snapshot_json::AdCampaignCreative,
        snapshot_live_directional_notices::LiveDirectionalNoticeServices,
        snapshot_route_map_loader::{
            RouteMapScheduleRead, RouteMapSnapshotServices, RouteMapSourceUnavailable,
            load_route_map_snapshot,
        },
        snapshot_terminal_details_loader::load_terminal_details_snapshot,
        snapshot_terminal_projection::HtmlToPlainTextOptions,
        snapshot_today_loader::{TodayPendingReads, TodaySettlement, load_today_route_snapshot},
    },
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, mpsc},
    time::Duration,
};
use tokio::runtime::Handle;

const NOTICE_BUDGET: Duration = Duration::from_millis(800);
const DOCUMENT_BUDGET: Duration = Duration::from_secs(4);

/// Select only route families bound to the exact live terminal and notices loader.
pub(super) fn supports(id: &str) -> bool {
    matches!(
        id,
        "terminal-details"
            | "terminal-alerts"
            | "mate-alerts"
            | "terminal-subscribe"
            | "mate-subscribe"
            | "terminal-map"
            | "mate-map"
            | "today"
            | "terminal-schedule"
            | "mate-schedule"
            | "terminal-cameras"
            | "mate-cameras"
    )
}

/// Resolve aliases and default mates against the same cache as the loaded document.
pub(super) struct CanonicalDirectory(pub(super) Option<Arc<TerminalActor>>);

impl CanonicalTerminalStore for CanonicalDirectory {
    type Error = ();

    /// Project only stable route identities and ordered mate IDs for canonical admission.
    async fn load_terminals(&mut self) -> Result<Vec<CanonicalTerminalRow>, ()> {
        let actor = self.0.as_ref().ok_or(())?;
        let directory = actor.sitemap().await.ok_or(())?;
        Ok(directory
            .terminals
            .into_iter()
            .map(|terminal| CanonicalTerminalRow {
                key: terminal.place.id.clone(),
                id: terminal.place.id,
                mate_ids: terminal.mates.into_iter().map(|mate| mate.id).collect(),
            })
            .collect())
    }
}

pub(super) struct Request {
    plan: PublicDocumentPlan,
    canonical_url: String,
    clock: u64,
    ad: Option<(Option<AdCampaignCreative>, String)>,
    content: Arc<content_sql::Database>,
    camera_frames: Option<Arc<super::camera_line_read::CameraLineRead>>,
    http_runtime: Handle,
}

impl Request {
    /// Send one owned admitted request to the current revision of the terminal cache.
    pub(super) fn load(
        request: SnapshotLoad<'_>,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
        runtime: &Handle,
        actor: &Arc<TerminalActor>,
        content: &Arc<content_sql::Database>,
        camera_frames: Option<Arc<super::camera_line_read::CameraLineRead>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        let DocumentLoad::Public(plan) = request.selected else {
            return Err(SnapshotLoadFailure::Integrity);
        };
        // compare the live and cache-selected binding before moving the creative across threads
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
            camera_frames,
            http_runtime: runtime.clone(),
        };
        let budget = if matches!(
            request.plan.matched.route.id,
            "terminal-cameras" | "mate-cameras"
        ) {
            Duration::from_secs(10)
        } else {
            DOCUMENT_BUDGET
        };
        let (send, receive) = mpsc::sync_channel(1);
        let actor = Arc::clone(actor);
        let task = runtime.spawn(async move {
            let _ = send.send(actor.browser_terminal_document(request).await);
        });
        match receive.recv_timeout(budget) {
            Ok(result) => result,
            Err(_) => {
                task.abort();
                Err(SnapshotLoadFailure::Unavailable)
            }
        }
    }

    /// Run the existing typed snapshot producer on the model-owned cache lane.
    pub(super) async fn project(
        self,
        models: WsfSeedReadyModels<'_>,
        docks: &BTreeMap<String, TerminalPoint>,
        service: &PublicScheduleService,
        schedule_cache: &WsfPublicScheduleCache,
        vessels: WsfVesselModelCacheRead,
        status: WsfStatus,
        history: Option<&Arc<historical_schedule_sql::Database>>,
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
        // camera snapshots have only frame-header and notice source capabilities
        if matches!(
            self.plan.matched.route.id,
            "terminal-cameras" | "mate-cameras"
        ) {
            let frames = self.camera_frames.ok_or(SnapshotLoadFailure::Unavailable)?;
            return super::browser_camera_documents::load(
                request,
                selected,
                models,
                docks,
                &self.http_runtime,
                frames,
                self.content,
            );
        }
        // schedule eligibility and source identity settle before either historical query
        if matches!(
            self.plan.matched.route.id,
            "terminal-schedule" | "mate-schedule"
        ) {
            let terms = DirectionalLiveTerminalRead::new(
                models.terminals,
                docks,
                models.bulletin_authority.clone(),
            );
            let reads = plan_directional_schedule_read(request, selected.clone(), &terms, convert)?;
            let current = PublicScheduleInput {
                arriving_id: &reads.arriving_id,
                departing_id: &reads.departing_id,
                date: &reads.current_date,
            };
            let next = PublicScheduleInput {
                date: &reads.next_date,
                ..current
            };
            let read_slot = async |input: PublicScheduleInput<'_>| {
                if let Some(history) = &history {
                    return historical_schedule::read_passive(
                        input,
                        service,
                        schedule_cache,
                        &vessels,
                        status,
                        &mut history.effects(),
                    )
                    .await;
                }
                let mut read = WsfPublicScheduleRead {
                    cache: schedule_cache,
                    clock: MapClock {
                        millis: self.clock,
                        status,
                    },
                    effects: (),
                    history: (),
                    named_zones: (),
                };
                // local seed-only profile has no authority to fabricate completed historical absence
                let today = ferry_application::jobs::forecast_pacific_calendar::ForecastPacificCalendar::project_service_date(self.clock as f64 / 1000.0)
                    .map_err(|_| ())?.ok_or(())?;
                if input.date < today.as_str() {
                    return Err(());
                }
                Ok(service.get_current_ssr_schedule(input, &mut read))
            };
            let mut content_effects = self.content.effects();
            let content = read_public_content(&mut content_effects);
            let (current, next, notices) =
                futures_util::future::join3(read_slot(current), read_slot(next), content).await;
            let sources = ActualDirectionalScheduleServices::new(
                models.terminals,
                docks,
                DirectionalSources {
                    authority: models.bulletin_authority.clone(),
                    reads,
                    current: RefCell::new(current.ok()),
                    next: RefCell::new(next.ok()),
                    notices: RefCell::new(notices.ok()),
                    status,
                },
            );
            return load_directional_schedule_snapshot(request, selected, &sources);
        }
        let read_notices = || {
            let (send, receive) = mpsc::sync_channel(1);
            let content = Arc::clone(&self.content);
            let task = self.http_runtime.spawn(async move {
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
        };
        // maps need a schedule observation and a conditional vessel directory
        if matches!(self.plan.matched.route.id, "terminal-map" | "mate-map") && selected.is_none() {
            return load_route_map_snapshot(
                request,
                &MapSources {
                    models,
                    docks,
                    service,
                    schedule_cache,
                    vessels,
                    notices: read_notices,
                    clock: MapClock {
                        millis: self.clock,
                        status,
                    },
                },
            );
        }
        // both Today reads are current or future and must remain passive
        if self.plan.matched.route.id == "today" && selected.is_none() {
            let sources = ActualTodaySnapshotServices::new(
                models.terminals,
                docks,
                TodaySources {
                    bulletin: models.bulletin_authority.clone(),
                    service,
                    schedule_cache,
                    notices: read_notices,
                    clock: MapClock {
                        millis: self.clock,
                        status,
                    },
                },
            );
            return load_today_route_snapshot(request, &sources);
        }
        let sources = LiveDirectionalNoticeServices::new(
            models.terminals,
            docks,
            || models.bulletin_authority.clone(),
            read_notices,
            convert,
        );
        match self.plan.matched.route.id {
            "terminal-details" => load_terminal_details_snapshot(request, selected, &sources),
            "terminal-alerts" | "mate-alerts" | "terminal-subscribe" | "mate-subscribe"
                if selected.is_none() =>
            {
                load_directional_alert_snapshot(request, &sources)
            }
            _ => Err(SnapshotLoadFailure::Integrity),
        }
    }
}

/// Convert only the reviewed no-wrap terminal source format.
fn convert(text: &str, options: HtmlToPlainTextOptions) -> Result<String, ()> {
    if options.wordwrap {
        return Err(());
    }
    ferry_application::format_public_wsf_html(text, options.preserve_newlines).map_err(|_| ())
}

#[derive(Clone, Copy)]
struct MapClock {
    millis: u64,
    status: WsfStatus,
}

impl WsfPublicScheduleReadClock for MapClock {
    /// Use the fixed snapshot attempt clock for the already cached schedule.
    fn now_milliseconds(&mut self) -> f64 {
        self.millis as f64
    }

    /// Keep the actor's status projection separate from schedule data.
    fn wsf_status(&mut self) -> WsfStatus {
        self.status
    }
}

struct MapSources<'a, F> {
    models: WsfSeedReadyModels<'a>,
    docks: &'a BTreeMap<String, TerminalPoint>,
    service: &'a PublicScheduleService,
    schedule_cache: &'a WsfPublicScheduleCache,
    vessels: WsfVesselModelCacheRead,
    notices: F,
    clock: MapClock,
}

impl<'a, F: Fn() -> Result<PublicContent, ()>> RouteMapSnapshotServices for MapSources<'a, F> {
    type Terminals = DirectionalLiveTerminalRead<'a, SeedCatalog>;
    type VesselDirectory = WsfVesselModelCacheRead;
    type Notices = PublicContent;

    /// Resolve the exact selected direction from the held public terminal directory.
    fn read_terminals(&self) -> Result<Self::Terminals, RouteMapSourceUnavailable> {
        Ok(DirectionalLiveTerminalRead::new(
            self.models.terminals,
            self.docks,
            self.models.bulletin_authority.clone(),
        ))
    }

    /// Read the existing schedule revision without provider, forecast or history work.
    fn with_cached_schedule<T>(
        &self,
        request: DirectionalScheduleRequest<'_>,
        use_read: impl FnOnce(Result<RouteMapScheduleRead<'_>, RouteMapSourceUnavailable>) -> T,
    ) -> T {
        let mut read = WsfPublicScheduleRead {
            cache: self.schedule_cache,
            clock: self.clock,
            effects: (),
            history: (),
            named_zones: (),
        };
        let observation = self.service.get_current_ssr_schedule(
            PublicScheduleInput {
                arriving_id: request.arriving_id,
                departing_id: request.departing_id,
                date: request.date,
            },
            &mut read,
        );
        with_actual_route_map_schedule(&observation, |read| use_read(Ok(read)))
    }

    /// Supply only actual detached vessel observations selected by the map loader.
    fn read_vessel_directory(&self) -> Result<Self::VesselDirectory, RouteMapSourceUnavailable> {
        Ok(self.vessels.clone())
    }

    /// Preserve source ordering and unavailable notice evidence.
    fn read_notices(&self) -> Result<PublicContent, RouteMapSourceUnavailable> {
        (self.notices)().map_err(|_| RouteMapSourceUnavailable)
    }

    /// Reuse the native converter without exposing diagnostics to the renderer.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, RouteMapSourceUnavailable> {
        convert(html, options).map_err(|_| RouteMapSourceUnavailable)
    }
}

struct TodaySources<'a, F> {
    bulletin: SeedCatalog,
    service: &'a PublicScheduleService,
    schedule_cache: &'a WsfPublicScheduleCache,
    notices: F,
    clock: MapClock,
}

impl<F: Fn() -> Result<PublicContent, ()>> ActualTodaySourceEffects for TodaySources<'_, F> {
    type Authority = SeedCatalog;
    type ScheduleRead = PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>;
    type WsfRead = WsfStatus;
    type NoticesRead = Result<PublicContent, ()>;
    type FailedDrain = ();
    type Error = ();

    /// Bind new source normalization custody to the held real terminal cache.
    fn terminal_authority(&self) -> Result<SeedCatalog, ()> {
        Ok(self.bulletin.clone())
    }

    /// Freeze one owned publication without initiating active schedule work.
    fn start_schedule(&self, request: ActualTodayScheduleRequest) -> Self::ScheduleRead {
        let mut read = WsfPublicScheduleRead {
            cache: self.schedule_cache,
            clock: self.clock,
            effects: (),
            history: (),
            named_zones: (),
        };
        self.service.get_current_ssr_schedule(
            PublicScheduleInput {
                arriving_id: &request.arriving_id,
                date: &request.date,
                departing_id: &request.departing_id,
            },
            &mut read,
        )
    }

    /// Sample the held status without connecting to other sources.
    fn start_wsf(&self) -> WsfStatus {
        self.clock.status
    }

    /// Observe the only network-backed dependency after the cache reads have started.
    fn start_notices(&self) -> Self::NoticesRead {
        (self.notices)()
    }

    /// Join exact passive results; a rejected notices read cannot invent a value.
    fn settle(
        &self,
        pending: TodayPendingReads<Self::ScheduleRead, Self::WsfRead, Self::NoticesRead>,
    ) -> TodaySettlement<ActualTodayGroup, ()> {
        let Ok(notices) = pending.notices else {
            return TodaySettlement::Failed(());
        };
        TodaySettlement::Complete(ActualTodayGroup {
            current: pending.current,
            next: pending.next,
            wsf: pending.wsf,
            notices,
        })
    }

    /// The three in-memory observations already settled, and the SQL owner was bounded.
    fn retain_failed(&self, (): ()) {}

    /// Both deployment and local renderer use the Node owner's UTC source timezone.
    fn schedule_source_offset_minutes(&self, _: i64) -> Result<i32, ()> {
        Ok(0)
    }

    /// Use actual compiled HTML conversion without shipping the source HTML to Node.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, ()> {
        convert(html, options)
    }
}

type ScheduleSnapshot = PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>;

struct DirectionalSources {
    authority: SeedCatalog,
    reads: DirectionalScheduleReadPlan,
    current: RefCell<Option<ScheduleSnapshot>>,
    next: RefCell<Option<ScheduleSnapshot>>,
    notices: RefCell<Option<PublicContent>>,
    status: WsfStatus,
}

impl ActualDirectionalScheduleEffects for DirectionalSources {
    type Authority = SeedCatalog;
    type ScheduleRead = Option<ScheduleSnapshot>;
    type WsfRead = WsfStatus;
    type NoticesRead = Option<PublicContent>;
    type FailedDrain = ();
    type Error = ();

    /// Give the projection owner its own snapshot-scoped normalization authority.
    fn terminal_authority(&self) -> Result<SeedCatalog, ()> {
        Ok(self.authority.clone())
    }

    /// Consume the observation only when its canonical request echoes exactly match.
    fn start_passive_schedule(&self, request: OwnedPassiveScheduleRequest) -> Self::ScheduleRead {
        if request.arriving_id != self.reads.arriving_id
            || request.departing_id != self.reads.departing_id
        {
            return None;
        }
        if request.date == self.reads.current_date {
            return self.current.borrow_mut().take();
        }
        if request.date == self.reads.next_date {
            return self.next.borrow_mut().take();
        }
        None
    }

    /// Return the state captured beside the actual passive reads.
    fn start_wsf(&self) -> WsfStatus {
        self.status
    }

    /// Consume only one public notices observation.
    fn start_notices(&self) -> Self::NoticesRead {
        self.notices.borrow_mut().take()
    }

    /// Treat any missing or failed source as transient, never a negative answer.
    fn settle(
        &self,
        pending: DirectionalSchedulePendingReads<
            Self::ScheduleRead,
            Self::WsfRead,
            Self::NoticesRead,
        >,
    ) -> DirectionalScheduleSettlement<ActualDirectionalScheduleGroup, ()> {
        let (Some(current), Some(next), Some(notices)) =
            (pending.current, pending.next, pending.notices)
        else {
            return DirectionalScheduleSettlement::Failed(());
        };
        DirectionalScheduleSettlement::Complete(ActualDirectionalScheduleGroup {
            current,
            next,
            notices,
            wsf: pending.wsf,
        })
    }

    /// All physical requests were joined before entering the renderer contract.
    fn retain_failed(&self, (): ()) {}

    /// Preserve the installed UTC source time for schedule guidance.
    fn schedule_source_offset_minutes(&self, _: i64) -> Result<i32, ()> {
        Ok(0)
    }

    /// Use the pinned native text converter.
    fn html_to_plain_text(
        &self,
        html: &str,
        settings: HtmlToPlainTextOptions,
    ) -> Result<String, ()> {
        convert(html, settings)
    }
}
