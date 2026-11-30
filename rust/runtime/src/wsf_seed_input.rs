//! Decode the reviewed bundled WSF core snapshot into the existing typed cache inputs.

use ferry_application::jobs::{
    wsf_camera_refresh::{
        CameraImageRecord, CameraLocationRecord, CameraOwnerRecord, CameraPatchField,
        ConfiguredCameraRecord, WsfCameraOwnerUrl,
    },
    wsf_route_refresh::{WsfRouteDetails, WsfRouteProjection},
    wsf_seed::WsfSeedRecord,
    wsf_terminal_refresh::{
        TerminalAddressRecord, TerminalBulletinRecord, TerminalCacheRecord, TerminalInfoRecord,
        TerminalWaitTimeRecord, WsfTerminalCoordinatePresence, WsfTerminalLocationOrder,
        WsfTerminalTextPresence,
    },
};
use serde::{Deserialize, Deserializer};
use serde_json::Value as JsonValue;
use std::{collections::BTreeMap, error::Error, fmt};

const BUNDLED_WSF_CORE: &[u8] = include_bytes!("../../../shared/data/wsf-core.json");

/// Retain the owned static route fields that cannot borrow the generated static catalog.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct WsfSeedRouteStaticData {
    pub(super) average_vehicle_capacity: Option<f64>,
    pub(super) date: String,
    pub(super) galley_hours: Option<Vec<WsfSeedGalleyHoursRule>>,
    pub(super) normal_vehicle_capacity: Option<f64>,
    pub(super) normal_vehicle_max_capacity: Option<f64>,
}

/// Preserve one bundled galley rule and its source array order without leaking strings.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct WsfSeedGalleyHoursRule {
    pub(super) days: Vec<f64>,
    pub(super) end_time: String,
    pub(super) start_time: String,
    pub(super) vessel_position: f64,
}

/// Pair the route cache projection with its source-ordered terminal identities.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct WsfSeedRouteData {
    pub(super) projection: WsfRouteProjection<WsfSeedRouteStaticData>,
    pub(super) terminal_ids: Vec<String>,
}

/// Keep seed-only terminal static fields beside the existing first-pass cache record.
#[derive(Clone, Debug)]
pub(super) struct WsfSeedTerminalData {
    pub(super) aliases: Vec<String>,
    pub(super) popularity: f64,
    pub(super) record: TerminalCacheRecord<TerminalBulletinRecord, ConfiguredCameraRecord>,
    pub(super) vessel_watch_url: String,
}

impl WsfSeedTerminalData {
    /// Expose only raw bulletin inputs for the canonical bulletin adapter to normalize.
    pub(super) fn raw_bulletins(&self) -> &[TerminalBulletinRecord] {
        &self.record.bulletins
    }
}

/// Own all three source snapshots in JavaScript `Object.values` order.
#[derive(Clone, Debug)]
pub(super) struct WsfSeedInput {
    generated_at: String,
    generated_from: String,
    cameras: Vec<WsfSeedRecord<ConfiguredCameraRecord>>,
    routes: Vec<WsfSeedRecord<WsfSeedRouteData>>,
    terminals: Vec<WsfSeedRecord<WsfSeedTerminalData>>,
}

impl WsfSeedInput {
    /// Parse the immutable checked-in snapshot without consulting a live provider.
    pub(super) fn bundled() -> Result<Self, WsfSeedInputError> {
        parse(BUNDLED_WSF_CORE)
    }

    /// Clone typed camera records for `WsfSeedEffects::seed_cameras`.
    pub(super) fn camera_records(&self) -> Vec<WsfSeedRecord<ConfiguredCameraRecord>> {
        self.cameras.clone()
    }

    /// Borrow the exact source generation timestamp without parsing or changing its timezone.
    pub(super) fn generated_at(&self) -> &str {
        &self.generated_at
    }

    /// Borrow the reviewed source description verbatim.
    pub(super) fn generated_from(&self) -> &str {
        &self.generated_from
    }

    /// Clone typed route records for `WsfSeedEffects::seed_routes`.
    pub(super) fn route_records(&self) -> Vec<WsfSeedRecord<WsfSeedRouteData>> {
        self.routes.clone()
    }

    /// Clone typed terminal records for `WsfSeedEffects::seed_terminals`.
    pub(super) fn terminal_records(&self) -> Vec<WsfSeedRecord<WsfSeedTerminalData>> {
        self.terminals.clone()
    }
}

/// Report only the rejected structural boundary, never bundled HTML or URLs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WsfSeedInputError {
    Decode,
    InvalidIdentity(&'static str),
    InvalidObjectKey(&'static str),
    InvalidRelations,
}

impl fmt::Display for WsfSeedInputError {
    /// Keep startup errors stable and free of reviewed source content.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode => formatter.write_str("invalid bundled WSF seed document"),
            Self::InvalidIdentity(section) => {
                write!(formatter, "invalid bundled WSF {section} identity")
            }
            Self::InvalidObjectKey(section) => {
                write!(formatter, "invalid bundled WSF {section} object key")
            }
            Self::InvalidRelations => {
                formatter.write_str("bundled WSF terminal relations must start empty")
            }
        }
    }
}

impl Error for WsfSeedInputError {}

/// Decode one complete source document before exposing any cache input.
fn parse(bytes: &[u8]) -> Result<WsfSeedInput, WsfSeedInputError> {
    let raw: RawRoot = serde_json::from_slice(bytes).map_err(|_| WsfSeedInputError::Decode)?;
    let cameras = ordered_records(raw.cameras, "camera")?
        .into_iter()
        .map(|(key, camera)| camera_record(key, camera))
        .collect::<Result<Vec<_>, _>>()?;
    let routes = ordered_records(raw.routes, "route")?
        .into_iter()
        .map(|(key, route)| route_record(key, route))
        .collect::<Result<Vec<_>, _>>()?;
    let terminals = ordered_records(raw.terminals, "terminal")?
        .into_iter()
        .map(|(key, terminal)| terminal_record(key, terminal))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(WsfSeedInput {
        generated_at: raw.generated_at,
        generated_from: raw.generated_from,
        cameras,
        routes,
        terminals,
    })
}

/// Reproduce JavaScript integer own-key ordering for the reviewed numeric-ID objects.
fn ordered_records<T>(
    records: BTreeMap<String, T>,
    section: &'static str,
) -> Result<Vec<(String, T)>, WsfSeedInputError> {
    let mut ordered = Vec::with_capacity(records.len());
    // validate every current key before relying on numeric object ordering
    for (key, record) in records {
        let Some(index) = javascript_array_index(&key) else {
            return Err(WsfSeedInputError::InvalidObjectKey(section));
        };
        ordered.push((index, key, record));
    }
    // Object.values emits array-index keys in ascending numeric order
    ordered.sort_by_key(|(index, _, _)| *index);
    Ok(ordered
        .into_iter()
        .map(|(_, key, record)| (key, record))
        .collect())
}

/// Accept only canonical JavaScript array-index property names except `2^32 - 1`.
fn javascript_array_index(key: &str) -> Option<u32> {
    let index = key.parse::<u32>().ok()?;
    // ToString(index) must round-trip and the sentinel is not an array index
    if index == u32::MAX || index.to_string() != key {
        return None;
    }
    Some(index)
}

/// Project one complete bundled camera through the existing presence-aware camera type.
fn camera_record(
    key: String,
    raw: RawCamera,
) -> Result<WsfSeedRecord<ConfiguredCameraRecord>, WsfSeedInputError> {
    // the source object key and model identity must never diverge
    if key != raw.id {
        return Err(WsfSeedInputError::InvalidIdentity("camera"));
    }
    let owner = raw.owner.map(|owner| CameraOwnerRecord {
        name: owner.name,
        url: match owner.url {
            Some(url) => WsfCameraOwnerUrl::Value(url),
            None => WsfCameraOwnerUrl::Null,
        },
    });
    Ok(WsfSeedRecord {
        id: raw.id.clone(),
        data: ConfiguredCameraRecord {
            car_capacity: CameraPatchField::Absent,
            cars_to_boat: CameraPatchField::Absent,
            id: raw.id,
            image: CameraPatchField::Value(CameraImageRecord {
                height: raw.image.height,
                url: raw.image.url,
                width: raw.image.width,
            }),
            is_active: CameraPatchField::Value(raw.is_active),
            location: CameraPatchField::Value(CameraLocationRecord {
                latitude: raw.location.latitude,
                longitude: raw.location.longitude,
            }),
            order_from_terminal: CameraPatchField::Absent,
            owner: CameraPatchField::Value(owner),
            terminal_id: CameraPatchField::Value(raw.terminal_id),
            title: CameraPatchField::Value(raw.title),
        },
    })
}

/// Project one bundled route while retaining owned date and galley metadata.
fn route_record(
    key: String,
    raw: RawRoute,
) -> Result<WsfSeedRecord<WsfSeedRouteData>, WsfSeedInputError> {
    // the source object key and model identity must never diverge
    if key != raw.id {
        return Err(WsfSeedInputError::InvalidIdentity("route"));
    }
    let galley_hours = raw.galley_hours.map(|rules| {
        rules
            .into_iter()
            .map(|rule| WsfSeedGalleyHoursRule {
                days: rule.days,
                end_time: rule.end_time,
                start_time: rule.start_time,
                vessel_position: rule.vessel_position,
            })
            .collect()
    });
    Ok(WsfSeedRecord {
        id: raw.id.clone(),
        data: WsfSeedRouteData {
            projection: WsfRouteProjection {
                details: WsfRouteDetails {
                    abbreviation: raw.abbreviation,
                    crossing_time: raw.crossing_time,
                    description: raw.description,
                    route_id: raw.id,
                },
                static_data: WsfSeedRouteStaticData {
                    average_vehicle_capacity: raw.average_vehicle_capacity,
                    date: raw.date,
                    galley_hours,
                    normal_vehicle_capacity: raw.normal_vehicle_capacity,
                    normal_vehicle_max_capacity: raw.normal_vehicle_max_capacity,
                },
            },
            terminal_ids: raw.terminal_ids,
        },
    })
}

/// Project one bundled terminal without approximating Bulletin model normalization.
fn terminal_record(
    key: String,
    raw: RawTerminal,
) -> Result<WsfSeedRecord<WsfSeedTerminalData>, WsfSeedInputError> {
    // the source object key and model identity must never diverge
    if key != raw.id {
        return Err(WsfSeedInputError::InvalidIdentity("terminal"));
    }
    // seed relations are deliberately empty until WsfSeedEffects performs its link pass
    if !raw.cameras.is_empty() || !raw.mates.is_empty() || !raw.routes.is_empty() {
        return Err(WsfSeedInputError::InvalidRelations);
    }
    let mut bulletins = Vec::with_capacity(raw.bulletins.len());
    // retain raw HTML for WsfBulletinTerminalAdapter and its installed HTML authority
    for bulletin in raw.bulletins {
        // a nested bulletin cannot be admitted under another terminal's identity
        if bulletin.terminal_id != raw.id {
            return Err(WsfSeedInputError::InvalidIdentity("bulletin"));
        }
        bulletins.push(TerminalBulletinRecord {
            body_html: bulletin.body_html,
            date: bulletin.date,
            terminal_id: bulletin.terminal_id,
            title: bulletin.title,
            url: bulletin.url,
        });
    }
    let wait_times = raw
        .wait_times
        .into_iter()
        .map(|wait| TerminalWaitTimeRecord {
            description: wait.description,
            time: wait.time,
            title: nullable_text(wait.title),
        })
        .collect();
    let id = raw.id;
    Ok(WsfSeedRecord {
        id: id.clone(),
        data: WsfSeedTerminalData {
            aliases: raw.aliases,
            popularity: raw.popularity,
            record: TerminalCacheRecord {
                abbreviation: raw.abbreviation,
                bulletins,
                cameras: Vec::new(),
                has_elevator: raw.has_elevator,
                has_food: raw.has_food,
                has_overhead_loading: raw.has_overhead_loading,
                has_restroom: raw.has_restroom,
                has_waiting_room: raw.has_waiting_room,
                id,
                info: TerminalInfoRecord {
                    ada: nullable_text(raw.info.ada),
                    airport: raw.info.airport,
                    bicycle: nullable_text(raw.info.bicycle),
                    construction: nullable_text(raw.info.construction),
                    food: nullable_text(raw.info.food),
                    lost: nullable_text(raw.info.lost),
                    motorcycle: nullable_text(raw.info.motorcycle),
                    parking: raw.info.parking,
                    security: nullable_text(raw.info.security),
                    train: nullable_text(raw.info.train),
                    truck: nullable_text(raw.info.truck),
                },
                latitude: WsfTerminalCoordinatePresence::Value(raw.location.latitude),
                location_address: TerminalAddressRecord {
                    city: nullable_text(raw.location.address.city),
                    line_one: nullable_text(raw.location.address.line_one),
                    line_two: nullable_text(raw.location.address.line_two),
                    state: nullable_text(raw.location.address.state),
                    zip: nullable_text(raw.location.address.zip),
                },
                location_link: nullable_text(raw.location.link),
                location_order: WsfTerminalLocationOrder::Provider,
                longitude: WsfTerminalCoordinatePresence::Value(raw.location.longitude),
                name: raw.name,
                terminal_url: raw.terminal_url,
                wait_times,
            },
            vessel_watch_url: raw.vessel_watch_url,
        },
    })
}

/// Preserve explicit null separately from present text for existing terminal projections.
fn nullable_text(value: Option<String>) -> WsfTerminalTextPresence {
    match value {
        Some(value) => WsfTerminalTextPresence::Value(value),
        None => WsfTerminalTextPresence::Null,
    }
}

/// Require the nullable property to exist while allowing its explicit JSON null value.
fn deserialize_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawRoot {
    cameras: BTreeMap<String, RawCamera>,
    generated_at: String,
    generated_from: String,
    routes: BTreeMap<String, RawRoute>,
    terminals: BTreeMap<String, RawTerminal>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawCamera {
    id: String,
    image: RawCameraImage,
    is_active: bool,
    location: RawLocationPoint,
    #[serde(deserialize_with = "deserialize_nullable")]
    owner: Option<RawCameraOwner>,
    terminal_id: String,
    title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawCameraImage {
    height: f64,
    url: String,
    width: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawLocationPoint {
    latitude: f64,
    longitude: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawCameraOwner {
    name: String,
    #[serde(deserialize_with = "deserialize_nullable")]
    url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawRoute {
    abbreviation: String,
    average_vehicle_capacity: Option<f64>,
    crossing_time: f64,
    date: String,
    description: String,
    galley_hours: Option<Vec<RawGalleyHoursRule>>,
    id: String,
    normal_vehicle_capacity: Option<f64>,
    normal_vehicle_max_capacity: Option<f64>,
    terminal_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawGalleyHoursRule {
    days: Vec<f64>,
    end_time: String,
    start_time: String,
    vessel_position: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawTerminal {
    abbreviation: String,
    aliases: Vec<String>,
    bulletins: Vec<RawBulletin>,
    cameras: Vec<JsonValue>,
    has_elevator: bool,
    has_food: bool,
    has_overhead_loading: bool,
    has_restroom: bool,
    has_waiting_room: bool,
    id: String,
    info: RawTerminalInfo,
    location: RawTerminalLocation,
    mates: Vec<JsonValue>,
    name: String,
    popularity: f64,
    routes: BTreeMap<String, JsonValue>,
    terminal_url: String,
    vessel_watch_url: String,
    wait_times: Vec<RawWaitTime>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawBulletin {
    #[serde(rename = "bodyHTML")]
    body_html: String,
    date: f64,
    terminal_id: String,
    title: String,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawTerminalInfo {
    #[serde(deserialize_with = "deserialize_nullable")]
    ada: Option<String>,
    airport: String,
    #[serde(deserialize_with = "deserialize_nullable")]
    bicycle: Option<String>,
    #[serde(deserialize_with = "deserialize_nullable")]
    construction: Option<String>,
    #[serde(deserialize_with = "deserialize_nullable")]
    food: Option<String>,
    #[serde(deserialize_with = "deserialize_nullable")]
    lost: Option<String>,
    #[serde(deserialize_with = "deserialize_nullable")]
    motorcycle: Option<String>,
    parking: String,
    #[serde(deserialize_with = "deserialize_nullable")]
    security: Option<String>,
    #[serde(deserialize_with = "deserialize_nullable")]
    train: Option<String>,
    #[serde(deserialize_with = "deserialize_nullable")]
    truck: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawTerminalLocation {
    address: RawTerminalAddress,
    latitude: f64,
    #[serde(deserialize_with = "deserialize_nullable")]
    link: Option<String>,
    longitude: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawTerminalAddress {
    #[serde(deserialize_with = "deserialize_nullable")]
    city: Option<String>,
    #[serde(rename = "line1", deserialize_with = "deserialize_nullable")]
    line_one: Option<String>,
    #[serde(rename = "line2", deserialize_with = "deserialize_nullable")]
    line_two: Option<String>,
    #[serde(deserialize_with = "deserialize_nullable")]
    state: Option<String>,
    #[serde(deserialize_with = "deserialize_nullable")]
    zip: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawWaitTime {
    description: String,
    time: f64,
    #[serde(deserialize_with = "deserialize_nullable")]
    title: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prove the real bundled snapshot retains counts, identities, order, nulls, and dates.
    #[test]
    fn actual_bundled_snapshot_is_typed_without_lossy_seed_normalization() {
        let input = WsfSeedInput::bundled().expect("bundled WSF seed");
        assert_eq!(
            input.generated_from(),
            "WSF public terminal and route metadata"
        );
        assert_eq!(input.generated_at(), "2026-06-21T06:25:48.518Z");

        let terminals = input.terminal_records();
        let routes = input.route_records();
        let cameras = input.camera_records();
        assert_eq!(terminals.len(), 19);
        assert_eq!(routes.len(), 10);
        assert_eq!(cameras.len(), 61);
        assert_eq!(
            terminals
                .iter()
                .map(|record| record.id.as_str())
                .collect::<Vec<_>>(),
            [
                "1", "3", "4", "5", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17",
                "18", "20", "21", "22"
            ]
        );
        assert_eq!(
            routes
                .iter()
                .map(|record| record.id.as_str())
                .collect::<Vec<_>>(),
            ["1", "3", "5", "6", "7", "8", "9", "13", "14", "15"]
        );
        assert_eq!(
            cameras
                .iter()
                .map(|record| record.id.as_str())
                .collect::<Vec<_>>(),
            [
                "1233", "9035", "9037", "9038", "9039", "9040", "9041", "9042", "9043", "9044",
                "9045", "9046", "9047", "9048", "9049", "9151", "9152", "9153", "9154", "9155",
                "9156", "9157", "9159", "9160", "9161", "9162", "9163", "9164", "9166", "9167",
                "9168", "9169", "9170", "9172", "9173", "9174", "9175", "9377", "9391", "9394",
                "9402", "9403", "9404", "9476", "9477", "9478", "9479", "9502", "9688", "9689",
                "9692", "9693", "9717", "9728", "9741", "9742", "9813", "9944", "10112", "10113",
                "10266"
            ]
        );

        let anacortes = &terminals[0].data;
        assert!(anacortes.aliases.is_empty());
        assert_eq!(anacortes.popularity, 0.0);
        assert_eq!(anacortes.raw_bulletins()[0].date, 1_781_907_734.0);
        assert!(anacortes.raw_bulletins()[0].body_html.starts_with("<p>"));
        assert_eq!(
            anacortes.record.info.construction,
            WsfTerminalTextPresence::Null
        );
        assert_eq!(
            anacortes.record.location_address.line_two,
            WsfTerminalTextPresence::Null
        );

        let san_juan_route = &routes[6].data;
        assert_eq!(san_juan_route.projection.static_data.date, "");
        assert_eq!(
            san_juan_route
                .projection
                .static_data
                .average_vehicle_capacity,
            Some(167.7)
        );
        assert_eq!(san_juan_route.terminal_ids, ["1", "10", "13", "15", "18"]);

        assert_eq!(cameras[0].data.owner, CameraPatchField::Value(None));
        let clinton = cameras
            .iter()
            .find(|record| record.id == "9172")
            .expect("Clinton camera");
        assert_eq!(
            clinton.data.owner,
            CameraPatchField::Value(Some(CameraOwnerRecord {
                name: "Whidbeytel.com".to_owned(),
                url: WsfCameraOwnerUrl::Value(
                    "https://www.whidbeytel.com/cams/clinton/".to_owned()
                ),
            }))
        );
    }
}
