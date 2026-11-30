//! Project captured Terminal publication revisions through the exact public SSR allow-list.

use std::rc::Rc;

use crate::jobs::{
    wsf_bulletin_cache::{WsfBulletinNormalizationAuthority, WsfCachedBulletin},
    wsf_bulletin_notifications::WsfBulletinLevel,
    wsf_camera_refresh::{CameraPatchField, ConfiguredCameraRecord, WsfCameraOwnerUrl},
    wsf_route_model_cache::WsfRoutePublication,
    wsf_route_static_authority::WsfRouteStaticMetadata,
    wsf_terminal_cache_effects::{WsfRefreshTerminalCache, WsfRefreshTerminalHandle},
    wsf_terminal_model_cache::{WsfTerminalPayloadPublication, WsfTerminalPublication},
    wsf_terminal_refresh::{WsfTerminalCoordinatePresence, WsfTerminalTextPresence},
};

use super::snapshot_terminal_projection::{
    BulletinLevel, DeferredTerminalProjectionInput, GalleyHoursRule, GuardedString,
    HtmlToPlainTextOptions, NullableNumber, TerminalAddressInput, TerminalBulletin, TerminalCamera,
    TerminalCameraImage, TerminalCameraOwner, TerminalCameraPoint, TerminalIdentity,
    TerminalInfoEntry, TerminalInfoKey, TerminalLocationInput, TerminalProjectionError,
    TerminalProjectionInput, TerminalProjectionSource, TerminalRouteEntry, TerminalRouteInput,
    TerminalWaitTimeInput, project_terminal, projected_terminal_json,
};
use crate::contract::TerminalPoint;

type ActualTerminalPayload = WsfTerminalPayloadPublication<
    crate::jobs::wsf_bulletin_cache::WsfBulletinHandle,
    crate::jobs::wsf_camera_model_cache::WsfCameraHandle,
    Vec<crate::jobs::wsf_route_model_cache::WsfRouteHandle<WsfRouteStaticMetadata>>,
>;
type ActualTerminalPublication = WsfTerminalPublication<
    crate::jobs::wsf_bulletin_cache::WsfBulletinHandle,
    crate::jobs::wsf_camera_model_cache::WsfCameraHandle,
    Vec<crate::jobs::wsf_route_model_cache::WsfRouteHandle<WsfRouteStaticMetadata>>,
>;

/// Freeze one raw `Terminal.serialize` revision without cloning its record graphs.
pub struct FrozenLiveTerminalProjection {
    publication: Rc<ActualTerminalPublication>,
    bulletin_publications: Vec<Rc<WsfCachedBulletin>>,
    route_prefixes: Vec<String>,
    camera_publications: Vec<Rc<ConfiguredCameraRecord>>,
    mate_publications: Vec<Rc<ActualTerminalPayload>>,
    route_publications: Vec<Rc<WsfRoutePublication<WsfRouteStaticMetadata>>>,
    dock: Option<TerminalPoint>,
}

impl FrozenLiveTerminalProjection {
    /// Borrow the frozen top-level terminal identity.
    pub fn identity(&self) -> TerminalIdentity<'_> {
        terminal_identity(&self.publication)
    }

    /// Borrow the frozen nested mate identities in serialized order.
    pub fn with_mate_identities<T>(
        &self,
        use_mates: impl FnOnce(&[TerminalIdentity<'_>]) -> T,
    ) -> T {
        let mates = self
            .mate_publications
            .iter()
            .map(|mate| terminal_identity(mate))
            .collect::<Vec<_>>();
        use_mates(&mates)
    }

    /// Borrow one complete or deferred source from only the captured raw revision.
    pub fn with_projection_source<T>(
        &self,
        use_source: impl FnOnce(LiveTerminalProjectionSource<'_>) -> T,
    ) -> Result<T, LiveTerminalProjectionGap> {
        self.with_projection_source_internal(false, use_source)
    }

    /// Borrow one complete raw input while preserving strict standalone rejection.
    fn with_projection_input<T>(
        &self,
        use_input: impl FnOnce(TerminalProjectionInput<'_>) -> T,
    ) -> Result<T, LiveTerminalProjectionGap> {
        self.with_projection_source_internal(true, |source| match source {
            LiveTerminalProjectionSource::Complete(input) => Ok(use_input(input)),
            LiveTerminalProjectionSource::DeferredIntegrity { gap, .. } => Err(gap),
        })?
    }

    /// Rebuild borrowed projector inputs from captured publication owners.
    fn with_projection_source_internal<T>(
        &self,
        reject_missing_static_early: bool,
        use_source: impl FnOnce(LiveTerminalProjectionSource<'_>) -> T,
    ) -> Result<T, LiveTerminalProjectionGap> {
        let publication = &self.publication;
        let static_data = publication.static_data.as_ref();
        // the strict standalone projector retains its accepted missing-static short circuit
        if reject_missing_static_early && static_data.is_none() {
            return Err(LiveTerminalProjectionGap::MissingStaticData {
                terminal_id: publication.record.id.clone(),
            });
        }

        let bulletins = self
            .bulletin_publications
            .iter()
            .zip(&self.route_prefixes)
            .map(|(bulletin, route_prefix)| terminal_bulletin(bulletin, route_prefix))
            .collect::<Vec<_>>();
        let cameras = self
            .camera_publications
            .iter()
            .map(|camera| terminal_camera(camera))
            .collect::<Result<Vec<_>, _>>();
        let mates = self
            .mate_publications
            .iter()
            .map(|mate| terminal_identity(mate))
            .collect::<Vec<_>>();
        let route_galleys = self
            .route_publications
            .iter()
            .map(|route| {
                route.projection.static_data.galley_hours.map(|rules| {
                    rules
                        .iter()
                        .map(|rule| GalleyHoursRule {
                            vessel_position: rule.vessel_position,
                            days: rule.days,
                            start_time: rule.start_time,
                            end_time: rule.end_time,
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>();
        let route_terminal_ids = self
            .route_publications
            .iter()
            .map(|route| {
                route
                    .terminal_ids
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let routes = self
            .route_publications
            .iter()
            .zip(&route_galleys)
            .zip(&route_terminal_ids)
            .map(|((route, galley), terminal_ids)| terminal_route(route, galley, terminal_ids))
            .collect::<Vec<_>>();
        let record = &publication.record;
        let identity = terminal_identity(publication);
        let info = terminal_info(&record.info);
        let wait_times = record
            .wait_times
            .iter()
            .map(|wait| TerminalWaitTimeInput {
                description: GuardedString::String(&wait.description),
                time: wait.time,
                title: guarded_text(&wait.title),
            })
            .collect::<Vec<_>>();
        let coordinates = terminal_coordinates(record, self.dock.clone());
        let gap = static_data
            .is_none()
            .then(|| LiveTerminalProjectionGap::MissingStaticData {
                terminal_id: record.id.clone(),
            })
            .or_else(|| cameras.as_ref().err().cloned())
            .or_else(|| coordinates.as_ref().err().cloned());
        match gap {
            Some(gap) => {
                // raw camera IDs remain available to work that precedes final validation
                let camera_ids = self
                    .camera_publications
                    .iter()
                    .map(|camera| camera.id.as_str())
                    .collect::<Vec<_>>();
                Ok(use_source(
                    LiveTerminalProjectionSource::DeferredIntegrity {
                        gap,
                        input: DeferredTerminalProjectionInput {
                            camera_ids: &camera_ids,
                            identity,
                            info: &info,
                            mates: Some(&mates),
                            routes: Some(&routes),
                            wait_times: &wait_times,
                        },
                    },
                ))
            }
            None => {
                // the absent gap proves every complete-only field is available
                let Some(static_data) = static_data else {
                    unreachable!("missing static data already produced a gap")
                };
                let Ok(cameras) = cameras else {
                    unreachable!("invalid camera already produced a gap")
                };
                let Ok((latitude, longitude)) = coordinates else {
                    unreachable!("invalid coordinates already produced a gap")
                };
                let address = TerminalAddressInput {
                    city: record.location_address.city.as_deref(),
                    line1: record.location_address.line_one.as_deref(),
                    line2: record.location_address.line_two.as_deref(),
                    state: record.location_address.state.as_deref(),
                    zip: record.location_address.zip.as_deref(),
                };
                Ok(use_source(LiveTerminalProjectionSource::Complete(
                    TerminalProjectionInput {
                        identity,
                        bulletins: &bulletins,
                        cameras: &cameras,
                        has_elevator: record.has_elevator,
                        has_food: record.has_food,
                        has_overhead_loading: record.has_overhead_loading,
                        has_restroom: record.has_restroom,
                        has_waiting_room: record.has_waiting_room,
                        info: &info,
                        location: TerminalLocationInput {
                            address: Some(address),
                            latitude,
                            link: record.location_link.as_deref(),
                            longitude,
                        },
                        mates: Some(&mates),
                        popularity: static_data.popularity,
                        routes: Some(&routes),
                        terminal_url: Some(&record.terminal_url),
                        vessel_watch_url: Some(&static_data.vessel_watch_url),
                        wait_times: &wait_times,
                    },
                )))
            }
        }
    }
}

/// Capture the exact raw terminal and child revisions sampled by serialization now.
pub fn capture_live_terminal_projection<A>(
    terminal: &WsfRefreshTerminalHandle<WsfRouteStaticMetadata>,
    dock: Option<TerminalPoint>,
    bulletin_authority: &mut A,
) -> FrozenLiveTerminalProjection
where
    A: WsfBulletinNormalizationAuthority,
{
    let publication = terminal.publication();
    // Terminal.serialize visits live bulletin children before every other model child
    let bulletin_publications = publication
        .record
        .bulletins
        .iter()
        .filter_map(|bulletin| {
            let current = bulletin.publication();
            (!current.ignore_all).then_some(current)
        })
        .collect::<Vec<_>>();
    let route_prefixes = bulletin_publications
        .iter()
        .map(|bulletin| bulletin.public_route_prefix(bulletin_authority))
        .collect::<Vec<_>>();
    let camera_publications = publication
        .record
        .cameras
        .iter()
        .map(|camera| camera.publication())
        .collect::<Vec<_>>();
    // nested mates and routes freeze their own live publications during recursion
    let mate_publications = publication
        .links
        .as_ref()
        .map(|links| {
            links
                .mates
                .iter()
                .map(|mate| mate.publication())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let route_publications = publication
        .routes
        .as_ref()
        .map(|routes| {
            routes
                .iter()
                .map(|route| route.publication())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    FrozenLiveTerminalProjection {
        publication,
        bulletin_publications,
        route_prefixes,
        camera_publications,
        mate_publications,
        route_publications,
        dock,
    }
}

/// Name a required coordinate that cannot cross the typed SSR contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveTerminalCoordinateField {
    Latitude,
    Longitude,
}

/// Preserve why one required coordinate cannot be represented by the existing projector.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveTerminalCoordinateGap {
    Missing,
    Null,
    NonFinite,
}

/// Report an actual cache state that the complete public SSR terminal type cannot represent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LiveTerminalProjectionGap {
    TerminalNotFound {
        terminal_id: String,
    },
    MissingStaticData {
        terminal_id: String,
    },
    Coordinate {
        field: LiveTerminalCoordinateField,
        state: LiveTerminalCoordinateGap,
    },
    IncompleteCamera {
        camera_id: String,
    },
    CameraOwnerUrl {
        camera_id: String,
    },
}

/// Preserve typed source gaps, HTML conversion rejection, and JSON scalar rejection separately.
#[derive(Clone, Debug, PartialEq)]
pub enum LiveTerminalProjectionError<E> {
    Gap(LiveTerminalProjectionGap),
    Projection(TerminalProjectionError<E>),
    NumberFormatting,
}

/// Retain an exact gap with only the real source work required before final validation.
#[derive(Clone, Debug, PartialEq)]
pub enum LiveTerminalProjectionSource<'a> {
    Complete(TerminalProjectionInput<'a>),
    DeferredIntegrity {
        gap: LiveTerminalProjectionGap,
        input: DeferredTerminalProjectionInput<'a>,
    },
}

impl<'a> LiveTerminalProjectionSource<'a> {
    /// Drop live-only diagnostics while retaining the shared projection source state.
    pub fn into_terminal_projection_source(self) -> TerminalProjectionSource<'a> {
        match self {
            Self::Complete(input) => TerminalProjectionSource::Complete(input),
            Self::DeferredIntegrity { input, .. } => {
                TerminalProjectionSource::DeferredIntegrity(input)
            }
        }
    }
}

/// Encode one current actual Terminal cache entry through `toTerminal` semantics.
pub fn project_live_terminal_json<A, E>(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    terminal_id: &str,
    route_date: &str,
    dock: Option<TerminalPoint>,
    bulletin_authority: &mut A,
    html_to_plain_text: impl FnMut(&str, HtmlToPlainTextOptions) -> Result<String, E>,
) -> Result<Vec<u8>, LiveTerminalProjectionError<E>>
where
    A: WsfBulletinNormalizationAuthority,
{
    let terminal = cache.get(terminal_id).ok_or_else(|| {
        LiveTerminalProjectionError::Gap(LiveTerminalProjectionGap::TerminalNotFound {
            terminal_id: terminal_id.to_owned(),
        })
    })?;
    with_live_terminal_projection_input(
        &terminal,
        dock,
        bulletin_authority,
        |input, _bulletin_authority| {
            let projected = project_terminal(input, route_date, html_to_plain_text)
                .map_err(LiveTerminalProjectionError::Projection)?;
            projected_terminal_json(&projected).map_err(|error| match error {
                TerminalProjectionError::NumberFormatting => {
                    LiveTerminalProjectionError::NumberFormatting
                }
                TerminalProjectionError::HtmlToPlainText(value) => match value {},
                TerminalProjectionError::DuplicateInfoKey
                | TerminalProjectionError::DuplicateRouteKey => {
                    unreachable!("projected terminal was already duplicate-checked")
                }
            })
        },
    )
    .map_err(LiveTerminalProjectionError::Gap)?
}

/// Borrow one actual held terminal through the complete raw projection callback.
pub fn with_live_terminal_projection_input<A, T>(
    terminal: &WsfRefreshTerminalHandle<WsfRouteStaticMetadata>,
    dock: Option<TerminalPoint>,
    bulletin_authority: &mut A,
    use_input: impl FnOnce(TerminalProjectionInput<'_>, &mut A) -> T,
) -> Result<T, LiveTerminalProjectionGap>
where
    A: WsfBulletinNormalizationAuthority,
{
    let publication = terminal.publication();
    // preserve the strict projector's missing-static stop before child serialization
    if publication.static_data.is_none() {
        return Err(LiveTerminalProjectionGap::MissingStaticData {
            terminal_id: publication.record.id.clone(),
        });
    }
    let frozen = capture_live_terminal_projection(terminal, dock, bulletin_authority);
    frozen.with_projection_input(|input| use_input(input, bulletin_authority))
}

/// Borrow one actual held terminal while deferring representable shape gaps to final validation.
pub fn with_live_terminal_projection_source<A, T>(
    terminal: &WsfRefreshTerminalHandle<WsfRouteStaticMetadata>,
    dock: Option<TerminalPoint>,
    bulletin_authority: &mut A,
    use_source: impl FnOnce(LiveTerminalProjectionSource<'_>, &mut A) -> T,
) -> Result<T, LiveTerminalProjectionGap>
where
    A: WsfBulletinNormalizationAuthority,
{
    let frozen = capture_live_terminal_projection(terminal, dock, bulletin_authority);
    frozen.with_projection_source(|source| use_source(source, bulletin_authority))
}

/// Borrow one cache text property without collapsing its runtime guard state early.
fn guarded_text(value: &WsfTerminalTextPresence) -> GuardedString<'_> {
    match value {
        WsfTerminalTextPresence::Absent => GuardedString::Missing,
        WsfTerminalTextPresence::Null => GuardedString::Null,
        WsfTerminalTextPresence::Value(value) => GuardedString::String(value),
    }
}

/// Retain the exact fixed own-key order created by the terminal refresh actor.
fn terminal_info(
    info: &crate::jobs::wsf_terminal_refresh::TerminalInfoRecord,
) -> [TerminalInfoEntry<'_>; 11] {
    [
        TerminalInfoEntry {
            key: TerminalInfoKey::Ada,
            value: guarded_text(&info.ada),
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Airport,
            value: GuardedString::String(&info.airport),
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Bicycle,
            value: guarded_text(&info.bicycle),
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Construction,
            value: guarded_text(&info.construction),
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Food,
            value: guarded_text(&info.food),
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Lost,
            value: guarded_text(&info.lost),
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Motorcycle,
            value: guarded_text(&info.motorcycle),
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Parking,
            value: GuardedString::String(&info.parking),
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Security,
            value: guarded_text(&info.security),
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Train,
            value: guarded_text(&info.train),
        },
        TerminalInfoEntry {
            key: TerminalInfoKey::Truck,
            value: guarded_text(&info.truck),
        },
    ]
}

/// Resolve public dock replacement or a representable pair of WSF coordinates.
fn terminal_coordinates(
    record: &crate::jobs::wsf_terminal_refresh::TerminalCacheRecord<
        crate::jobs::wsf_bulletin_cache::WsfBulletinHandle,
        crate::jobs::wsf_camera_model_cache::WsfCameraHandle,
    >,
    dock: Option<TerminalPoint>,
) -> Result<(f64, f64), LiveTerminalProjectionGap> {
    // applyTerminalDocks replaces both coordinates after model serialization.
    if let Some(dock) = dock {
        return Ok((
            required_coordinate(dock.latitude, LiveTerminalCoordinateField::Latitude)?,
            required_coordinate(dock.longitude, LiveTerminalCoordinateField::Longitude)?,
        ));
    }
    Ok((
        cached_coordinate(record.latitude, LiveTerminalCoordinateField::Latitude)?,
        cached_coordinate(record.longitude, LiveTerminalCoordinateField::Longitude)?,
    ))
}

/// Reject a nonfinite required coordinate before the complete SSR contract boundary.
fn required_coordinate(
    value: f64,
    field: LiveTerminalCoordinateField,
) -> Result<f64, LiveTerminalProjectionGap> {
    // public terminal validation requires a finite number rather than JSON null.
    if !value.is_finite() {
        return Err(LiveTerminalProjectionGap::Coordinate {
            field,
            state: LiveTerminalCoordinateGap::NonFinite,
        });
    }
    Ok(value)
}

/// Preserve missing and null cache coordinates as explicit typed gaps.
fn cached_coordinate(
    value: WsfTerminalCoordinatePresence,
    field: LiveTerminalCoordinateField,
) -> Result<f64, LiveTerminalProjectionGap> {
    match value {
        WsfTerminalCoordinatePresence::Absent => Err(LiveTerminalProjectionGap::Coordinate {
            field,
            state: LiveTerminalCoordinateGap::Missing,
        }),
        WsfTerminalCoordinatePresence::Null => Err(LiveTerminalProjectionGap::Coordinate {
            field,
            state: LiveTerminalCoordinateGap::Null,
        }),
        WsfTerminalCoordinatePresence::Value(value) => required_coordinate(value, field),
    }
}

/// Borrow one filtered normalized bulletin with its authority-resolved route prefix.
fn terminal_bulletin<'a>(
    bulletin: &'a WsfCachedBulletin,
    route_prefix: &'a str,
) -> TerminalBulletin<'a> {
    TerminalBulletin {
        body_html: &bulletin.body_html,
        body_text: &bulletin.body_text,
        date: bulletin.date,
        level: match bulletin.level {
            WsfBulletinLevel::Low => BulletinLevel::Low,
            WsfBulletinLevel::Info => BulletinLevel::Info,
            WsfBulletinLevel::High => BulletinLevel::High,
        },
        route_prefix,
        terminal_id: &bulletin.terminal_id,
        title: &bulletin.title,
        url: bulletin.url.as_deref().filter(|url| !url.is_empty()),
    }
}

/// Map one complete actual camera while refusing a non-string owner URL.
fn terminal_camera(
    camera: &ConfiguredCameraRecord,
) -> Result<TerminalCamera<'_>, LiveTerminalProjectionGap> {
    let owner = match camera_field(&camera.owner, &camera.id)? {
        Some(owner) => match &owner.url {
            WsfCameraOwnerUrl::Value(url) => Some(TerminalCameraOwner {
                name: &owner.name,
                url,
            }),
            WsfCameraOwnerUrl::Absent | WsfCameraOwnerUrl::Null => {
                return Err(LiveTerminalProjectionGap::CameraOwnerUrl {
                    camera_id: camera.id.clone(),
                });
            }
        },
        None => None,
    };
    let car_capacity = camera_field(&camera.car_capacity, &camera.id)?;
    let cars_to_boat = camera_field(&camera.cars_to_boat, &camera.id)?;
    let image = camera_field(&camera.image, &camera.id)?;
    let is_active = camera_field(&camera.is_active, &camera.id)?;
    let location = camera_field(&camera.location, &camera.id)?;
    let order_from_terminal = camera_field(&camera.order_from_terminal, &camera.id)?;
    let terminal_id = camera_field(&camera.terminal_id, &camera.id)?;
    let title = camera_field(&camera.title, &camera.id)?;
    Ok(TerminalCamera {
        car_capacity: nullable_integer(*car_capacity),
        cars_to_boat: nullable_integer(*cars_to_boat),
        id: &camera.id,
        image: TerminalCameraImage {
            height: image.height,
            url: &image.url,
            width: image.width,
        },
        is_active: *is_active,
        location: TerminalCameraPoint {
            latitude: location.latitude,
            longitude: location.longitude,
        },
        order_from_terminal: *order_from_terminal as f64,
        owner,
        terminal_id,
        title,
    })
}

/// Borrow one present Camera property or report the exact partial model gap.
fn camera_field<'a, T>(
    field: &'a CameraPatchField<T>,
    camera_id: &str,
) -> Result<&'a T, LiveTerminalProjectionGap> {
    match field {
        CameraPatchField::Value(value) => Ok(value),
        CameraPatchField::Absent => Err(LiveTerminalProjectionGap::IncompleteCamera {
            camera_id: camera_id.to_owned(),
        }),
    }
}

/// Preserve explicit null separately from one JavaScript integer value.
fn nullable_integer(value: Option<i64>) -> NullableNumber {
    match value {
        Some(value) => NullableNumber::Number(value as f64),
        None => NullableNumber::Null,
    }
}

/// Borrow only the privacy-reduced mate identity read by `toTerminal`.
fn terminal_identity(publication: &ActualTerminalPayload) -> TerminalIdentity<'_> {
    TerminalIdentity {
        abbreviation: &publication.record.abbreviation,
        id: &publication.record.id,
        name: &publication.record.name,
    }
}

/// Borrow one retained route through the exact public SSR route rebuild.
fn terminal_route<'a>(
    publication: &'a WsfRoutePublication<WsfRouteStaticMetadata>,
    galley: &'a Option<Vec<GalleyHoursRule<'a>>>,
    terminal_ids: &'a [&'a str],
) -> TerminalRouteEntry<'a> {
    let details = &publication.projection.details;
    let static_data = &publication.projection.static_data;
    TerminalRouteEntry {
        key: &details.route_id,
        route: TerminalRouteInput {
            abbreviation: &details.abbreviation,
            average_vehicle_capacity: static_data.average_vehicle_capacity,
            crossing_time: details.crossing_time,
            date: static_data.date.unwrap_or(""),
            description: &details.description,
            galley_hours: galley.as_deref(),
            id: &details.route_id,
            normal_vehicle_capacity: static_data.normal_vehicle_capacity,
            normal_vehicle_max_capacity: static_data.normal_vehicle_max_capacity,
            terminal_ids,
        },
    }
}

#[cfg(test)]
#[path = "snapshot_live_terminal_projection_tests.rs"]
mod tests;
