//! Route-pair geography for NWS weather messages.

use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

type Point = [f64; 2];
type Ring = Vec<Point>;
type Polygon = Vec<Ring>;

#[derive(Deserialize)]
pub(super) struct Geography {
    version: u8,
    terminals: BTreeMap<String, Terminal>,
    pairs: BTreeMap<String, Crossing>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Terminal {
    ugc: BTreeSet<String>,
    land_point: Option<Point>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Crossing {
    coverage: String,
    paths: Vec<Vec<Point>>,
    marine_zones: BTreeSet<String>,
}

#[derive(Deserialize)]
struct RouteGroup {
    #[serde(rename = "terminalIds")]
    ids: Vec<String>,
}

#[derive(Deserialize)]
struct TerminalCatalog {
    terminals: BTreeMap<String, CatalogTerminal>,
}

#[derive(Deserialize)]
struct CatalogTerminal {
    location: Option<Location>,
}

#[derive(Deserialize)]
struct Location {
    latitude: f64,
    longitude: f64,
}

pub(super) struct Routes {
    groups: BTreeMap<String, RouteGroup>,
    locations: BTreeMap<String, CatalogTerminal>,
    geography: Option<Geography>,
}

pub(super) struct Pair<'a> {
    crossing: &'a Crossing,
    terminals: [(&'a str, &'a Terminal, Point); 2],
}

impl Routes {
    /// load the embedded canonical data
    pub(super) fn load() -> Self {
        let groups =
            serde_json::from_str(include_str!("../../../shared/data/route-terminal-ids.json"))
                .expect("canonical route groups");
        let mut catalog: TerminalCatalog =
            serde_json::from_str(include_str!("../../../shared/data/wsf-core.json"))
                .expect("canonical terminal locations");
        let overrides: BTreeMap<String, CatalogTerminal> =
            serde_json::from_str(include_str!("../../../shared/data/terminals.json"))
                .expect("canonical terminal overrides");
        // resolve reviewed land points against effective locations
        catalog.terminals.extend(
            overrides
                .into_iter()
                .filter(|(_, terminal)| terminal.location.is_some()),
        );
        let geography: Option<Geography> =
            serde_json::from_str(include_str!("../../../shared/data/nws-geography.json")).ok();
        Self {
            groups,
            locations: catalog.terminals,
            geography: geography.filter(|source| source.version == 1),
        }
    }

    /// admit only canonical terminal mates
    pub(super) fn admits(&self, departing: &str, arriving: &str) -> bool {
        departing != arriving
            && self.groups.values().any(|group| {
                group.ids.iter().any(|id| id == departing)
                    && group.ids.iter().any(|id| id == arriving)
            })
    }

    /// resolve reviewed coverage in either direction
    pub(super) fn pair<'a>(&'a self, departing: &'a str, arriving: &'a str) -> Option<Pair<'a>> {
        let geography = self.geography.as_ref()?;
        let (first, second) = match departing.parse::<u16>().ok()? < arriving.parse::<u16>().ok()? {
            true => (departing, arriving),
            false => (arriving, departing),
        };
        let crossing = geography.pairs.get(&format!("{first}:{second}"))?;
        // require a complete crossing map
        if crossing.coverage != "reviewed"
            || crossing.marine_zones.is_empty()
            || crossing.paths.is_empty()
            || crossing
                .paths
                .iter()
                .any(|line| line.len() < 2 || !line.iter().copied().all(valid_point))
        {
            return None;
        }
        // use one land point and zone set per terminal
        let terminal = |id| {
            let terminal = geography.terminals.get(id)?;
            let location = self.locations.get(id)?.location.as_ref()?;
            let point = terminal
                .land_point
                .unwrap_or([location.longitude, location.latitude]);
            (!terminal.ugc.is_empty() && valid_point(point)).then_some((id, terminal, point))
        };
        Some(Pair {
            crossing,
            terminals: [terminal(departing)?, terminal(arriving)?],
        })
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Relevance<'a> {
    pub crossing: bool,
    pub terminal_ids: Vec<&'a str>,
}

impl Pair<'_> {
    /// test whether unknown geometry could affect this pair
    pub(super) fn could_match(&self, zones: &Codes) -> bool {
        zones.unknown || zones.ids.is_empty() || self.zone_match(zones).is_some()
    }

    /// qualify the reviewed footprint for one message
    pub(super) fn locate(&self, coverage: &Coverage) -> Result<Option<Relevance<'_>>, ()> {
        match &coverage.geometry {
            Geometry::Zones => {
                let matches = self.zone_match(&coverage.codes);
                // known matches remain safe with a supplemental unknown code
                if matches.is_none() && (coverage.codes.unknown || coverage.codes.ids.is_empty()) {
                    return Err(());
                }
                Ok(matches)
            }
            Geometry::Invalid => {
                // unrelated known regions need no geometry repair
                if self.could_match(&coverage.codes) {
                    return Err(());
                }
                Ok(None)
            }
            Geometry::Polygons(polygons) => {
                let terminal_ids = self
                    .terminals
                    .iter()
                    .filter_map(|(id, _, point)| {
                        (coverage.land && polygons.iter().any(|polygon| contains(polygon, *point)))
                            .then_some(*id)
                    })
                    .collect::<Vec<_>>();
                let crossing = (coverage.marine || coverage.unresolved_crossing)
                    && self
                        .crossing
                        .paths
                        .iter()
                        .any(|path| polygons.iter().any(|polygon| intersects(polygon, path)));
                // require a typed marine classification for a precise crossing match
                if crossing && coverage.unresolved_crossing {
                    return Err(());
                }
                Ok(relevant(crossing, terminal_ids))
            }
        }
    }

    /// match only official reviewed zone memberships
    fn zone_match(&self, codes: &Codes) -> Option<Relevance<'_>> {
        let crossing = !self.crossing.marine_zones.is_disjoint(&codes.ids);
        let terminal_ids = self
            .terminals
            .iter()
            .filter_map(|(id, terminal, _)| (!terminal.ugc.is_disjoint(&codes.ids)).then_some(*id))
            .collect();
        relevant(crossing, terminal_ids)
    }
}

// require at least one match
fn relevant(crossing: bool, terminal_ids: Vec<&str>) -> Option<Relevance<'_>> {
    (crossing || !terminal_ids.is_empty()).then_some(Relevance {
        crossing,
        terminal_ids,
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Codes {
    pub ids: BTreeSet<String>,
    unknown: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Coverage {
    pub codes: Codes,
    geometry: Geometry,
    land: bool,
    marine: bool,
    unresolved_crossing: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Geometry {
    Zones,
    Polygons(Vec<Polygon>),
    Invalid,
}

impl Coverage {
    // require complete official segment identifiers
    pub(super) fn has_certain_zones(&self) -> bool {
        !self.codes.unknown && !self.codes.ids.is_empty()
    }

    // identify a possible shared official segment
    pub(super) fn may_share_scope(&self, other: &Self) -> bool {
        !self.has_certain_zones()
            || !other.has_certain_zones()
            || !self.codes.ids.is_disjoint(&other.codes.ids)
    }

    // require geography that can support a replacement
    pub(super) fn can_replace(&self) -> bool {
        match self.geometry {
            Geometry::Zones => self.has_certain_zones(),
            Geometry::Polygons(_) => !self.unresolved_crossing,
            Geometry::Invalid => false
        }
    }

    // preserve only the proved official zone scope
    pub(super) fn for_zones(ids: BTreeSet<String>) -> Self {
        Self {
            codes: Codes { ids, unknown: false },
            geometry: Geometry::Zones,
            land: false,
            marine: false,
            unresolved_crossing: false
        }
    }

    // remove only proved retired zones without widening a footprint
    pub(super) fn remove_zones(&mut self, source: &Self) -> Option<bool> {
        // unknown scope cannot prove safe subtraction
        if !self.has_certain_zones() || !source.has_certain_zones() {
            return None;
        }
        // retire the whole message when every segment is covered
        if self.codes.ids.is_subset(&source.codes.ids) {
            return Some(true);
        }
        // a polygon cannot be clipped using identifiers alone
        if matches!(self.geometry, Geometry::Zones) {
            self.codes.ids.retain(|id| !source.codes.ids.contains(id));
            return Some(false);
        }
        None
    }

    /// resolve official UGC codes and decode any precise footprint
    pub(super) fn decode(feature: &Value, properties: &Value) -> Self {
        let mut codes = Codes::default();
        // accept codes from either official geographic field
        for (field, zone_urls) in [
            (properties.get("affectedZones"), true),
            (properties.pointer("/geocode/UGC"), false),
        ] {
            // absent supplemental geography is allowed
            let Some(field) = field else { continue };
            // malformed geography cannot establish complete coverage
            let Some(values) = field.as_array() else {
                codes.unknown = true;
                continue;
            };
            // preserve all usable geographic identifiers
            for value in values {
                let id = value.as_str().and_then(|value| match zone_urls {
                    true => affected_zone(value),
                    false => Some(value),
                });
                // unknown values cannot exclude a relevant route
                if let Some(id) = id.filter(|value| valid_ugc(value)) {
                    codes.ids.insert(id.to_owned());
                } else {
                    codes.unknown = true;
                }
            }
        }
        let event = properties.get("event").and_then(Value::as_str);
        // retain the documented marine warning and watch families
        let marine_product = matches!(
            event,
            Some(
                "Special Marine Warning"
                    | "Marine Weather Statement"
                    | "Gale Warning"
                    | "Gale Watch"
                    | "Storm Warning"
                    | "Storm Watch"
                    | "Hurricane Force Wind Warning"
                    | "Hurricane Force Wind Watch"
                    | "Hazardous Seas Warning"
                    | "Hazardous Seas Watch"
                    | "Heavy Freezing Spray Warning"
                    | "Heavy Freezing Spray Watch"
                    | "Freezing Spray Advisory"
                    | "Small Craft Advisory"
                    | "Dense Fog Advisory for Marine Areas"
            )
        );
        let tsunami = matches!(
            event,
            Some("Tsunami Warning" | "Tsunami Watch" | "Tsunami Advisory")
        );
        let marine = tsunami || marine_product || codes.ids.iter().any(|code| marine_ugc(code));
        let land = tsunami || !marine || codes.ids.iter().any(|code| !marine_ugc(code));
        let unresolved_crossing = !marine && (codes.unknown || codes.ids.is_empty());
        let geometry = match feature.get("geometry") {
            None => Geometry::Invalid,
            Some(Value::Null) => Geometry::Zones,
            Some(geometry) => polygons(geometry).map_or(Geometry::Invalid, Geometry::Polygons),
        };
        Self {
            codes,
            geometry,
            land,
            marine,
            unresolved_crossing,
        }
    }
}

// allow only official zone URL forms
fn affected_zone(value: &str) -> Option<&str> {
    let (kind, id) = value
        .strip_prefix("https://api.weather.gov/zones/")?
        .split_once('/')?;
    matches!(
        kind,
        "forecast" | "county" | "fire" | "coastal" | "offshore" | "public" | "marine"
    )
    .then_some(id)
}

// distinguish official marine regions
fn marine_ugc(code: &str) -> bool {
    matches!(
        code.get(..2),
        Some(
            "AN" | "AM"
                | "GM"
                | "LM"
                | "LH"
                | "LC"
                | "LE"
                | "LO"
                | "LS"
                | "PK"
                | "PH"
                | "PM"
                | "PS"
                | "PZ"
                | "SL"
        )
    )
}

// validate structural UGC syntax
fn valid_ugc(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 6
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && matches!(bytes[2], b'C' | b'Z')
        && bytes[3..].iter().all(u8::is_ascii_digit)
}

// validate finite longitude and latitude
fn valid_point([lon, lat]: Point) -> bool {
    (-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat)
}

// decode finite polygon and multipolygon rings
fn polygons(geometry: &Value) -> Option<Vec<Polygon>> {
    let coordinates = geometry.get("coordinates")?.as_array()?;
    let kind = geometry.get("type")?.as_str()?;
    let values = match kind {
        "Polygon" => std::slice::from_ref(geometry.get("coordinates")?),
        "MultiPolygon" => coordinates.as_slice(),
        _ => return None,
    };
    // empty geometry cannot prove a geographic miss
    if values.is_empty() {
        return None;
    }
    values
        .iter()
        .map(|value| {
            let rings = value.as_array()?;
            // require one exterior ring
            if rings.is_empty() {
                return None;
            }
            rings
                .iter()
                .map(|ring| {
                    let points = ring
                        .as_array()?
                        .iter()
                        .map(|value| {
                            let coordinates = value.as_array()?;
                            let point = [
                                coordinates.first()?.as_f64()?,
                                coordinates.get(1)?.as_f64()?,
                            ];
                            valid_point(point).then_some(point)
                        })
                        .collect::<Option<Ring>>()?;
                    let origin = *points.first()?;
                    let twice_area = points
                        .windows(2)
                        .map(|edge| side(origin, edge[0], edge[1]))
                        .sum::<f64>();
                    (points.len() >= 4 && points.first() == points.last() && twice_area != 0.0)
                        .then_some(points)
                })
                .collect()
        })
        .collect()
}

// calculate local signed orientation
fn side(a: Point, b: Point, point: Point) -> f64 {
    (b[0] - a[0]) * (point[1] - a[1]) - (b[1] - a[1]) * (point[0] - a[0])
}

// include points along polygon boundaries
fn on_segment(a: Point, b: Point, point: Point) -> bool {
    const EPSILON: f64 = 1e-12;
    side(a, b, point).abs() <= EPSILON
        && (0..2).all(|axis| {
            (a[axis].min(b[axis]) - EPSILON..=a[axis].max(b[axis]) + EPSILON).contains(&point[axis])
        })
}

// count interior crossings and identify boundary contact
fn in_ring(ring: &Ring, point: Point) -> (bool, bool) {
    let mut inside = false;
    // test each closed ring edge
    for edge in ring.windows(2) {
        let [a, b] = [edge[0], edge[1]];
        // an edge itself belongs to the footprint
        if on_segment(a, b, point) {
            return (true, true);
        }
        // flip on edges crossing the horizontal ray
        if (a[1] > point[1]) != (b[1] > point[1])
            && point[0] < a[0] + (point[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1])
        {
            inside = !inside;
        }
    }
    (inside, false)
}

// honor interior holes and include their boundaries
fn contains(polygon: &Polygon, point: Point) -> bool {
    in_ring(&polygon[0], point).0
        && !polygon[1..]
            .iter()
            .any(|ring| in_ring(ring, point) == (true, false))
}

// qualify proper crossings and endpoint contact
fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    on_segment(a, b, c)
        || on_segment(a, b, d)
        || on_segment(c, d, a)
        || on_segment(c, d, b)
        || ((side(a, b, c) > 0.0) != (side(a, b, d) > 0.0)
            && (side(c, d, a) > 0.0) != (side(c, d, b) > 0.0))
}

// intersect the reviewed path with the precise footprint
fn intersects(polygon: &Polygon, line: &[Point]) -> bool {
    line.iter().any(|point| contains(polygon, *point))
        || line.windows(2).any(|segment| {
            polygon.iter().any(|ring| {
                ring.windows(2)
                    .any(|edge| segments_cross(segment[0], segment[1], edge[0], edge[1]))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    // distinguish hole interiors from crossings
    fn polygon_holes_and_edge_contact() {
        let features = json!({"type":"Polygon", "coordinates":[
            [[0,0],[4,0],[4,4],[0,4],[0,0]],
            [[1,1],[3,1],[3,3],[1,3],[1,1]]
        ]});
        let polygons = polygons(&features).unwrap();
        let polygon = &polygons[0];
        assert!(!intersects(polygon, &[[1.2, 2.], [2.8, 2.]]));
        assert!(intersects(polygon, &[[-1., 2.], [5., 2.]]));
        assert!(intersects(polygon, &[[-1., 0.], [0., 0.]]));
        assert!(contains(polygon, [1., 2.]));
        assert!(!contains(polygon, [2., 2.]));
    }

    #[test]
    // reject swapped latitude and longitude
    fn polygons_require_valid_points() {
        assert!(
            polygons(&json!({"type":"Polygon","coordinates":[
                [[47,-122],[47,-123],[48,-123],[47,-122]]
            ]}))
            .is_none()
        );
    }
}
