#!/usr/bin/env python3
"""Build the reviewed WSF and NWS geography used by route weather advisories."""

import argparse
import csv
import json
import re
from datetime import datetime
from hashlib import sha256
from io import BytesIO, TextIOWrapper
from itertools import combinations, pairwise
from math import cos, hypot, isfinite, radians
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from urllib.request import Request, urlopen
from zipfile import ZipFile
from zoneinfo import ZoneInfo

ROOT = Path(__file__).resolve().parents[1]
DATA = ROOT / "shared/data"
OUTPUT = DATA / "nws-geography.json"
GTFS_URL = "https://business.wsdot.wa.gov/Transit/csv_files/wsf/google_transit.zip"
NWS_URL = "https://api.weather.gov"
MARINE_IDS = tuple(f"PZZ{i}" for i in range(130, 136))
FERRY_LAYER = (
    "https://data.wsdot.wa.gov/arcgis/rest/services/Shared/FerryRoutes/FeatureServer/1"
)
MUKILTEO_PATH = (
    FERRY_LAYER
    + "/query?"
    + urlencode(
        {
            "objectIds": 32,
            "outFields": "OBJECTID,Owner,SR,Display",
            "outSR": 4326,
            "f": "geojson",
        }
    )
)
MUKILTEO_LAND = (-122.2973, 47.9502)
MUKILTEO_SITE = (
    "https://www.wsdot.wa.gov/publications/manuals/fulltext/M3082/AppendixR.pdf#page=12"
)
MAX_ENDPOINT_METERS = 250
MAX_DOCK_ALIGNMENT_METERS = 300
MAX_LAND_OFFSET_METERS = 350


# canonical json
def encode(value):
    return json.dumps(value, indent=2, ensure_ascii=False) + "\n"


# sequence the official source reads
def download(url):
    request = Request(
        url, headers={"User-Agent": "Ferry FYI geography (https://ferry.fyi)"}
    )
    with urlopen(request, timeout=20) as response:
        return response.read()


# record the exact source bytes
def source(url, raw, **extra):
    return {"url": url, "sha256": sha256(raw).hexdigest(), **extra}


# derive unordered crossing pairs
def pair_key(left, right):
    return ":".join(sorted((left, right), key=int))


# read route membership and canonical dock points
def canonical_geography():
    routes = json.loads((DATA / "route-terminal-ids.json").read_text())
    terminals = json.loads((DATA / "wsf-core.json").read_text())["terminals"]
    overrides = json.loads((DATA / "terminals.json").read_text())
    pairs = sorted(
        {
            pair_key(left, right)
            # retain every selected crossing
            for route in routes.values()
            for left, right in combinations(route["terminalIds"], 2)
        },
        key=lambda key: tuple(map(int, key.split(":"))),
    )
    ids = sorted({terminal for pair in pairs for terminal in pair.split(":")}, key=int)
    docks = {}
    # use the effective app location for each terminal
    for terminal in ids:
        location = overrides.get(terminal, {}).get(
            "location", terminals[terminal]["location"]
        )
        docks[terminal] = (location["longitude"], location["latitude"])
    return pairs, docks


# bind the artifact to route and dock authority
def canonical_digest(pairs, docks):
    return sha256(encode({"pairs": pairs, "docks": docks}).encode()).hexdigest()


# read one feed table
def table(archive, name):
    with TextIOWrapper(
        archive.open(f"{name}.txt"), encoding="utf-8-sig", newline=""
    ) as data:
        return list(csv.DictReader(data))


# compare a local endpoint distance
def meters(a, b):
    return 111_195 * hypot((a[0] - b[0]) * cos(radians((a[1] + b[1]) / 2)), a[1] - b[1])


# resolve source stop into the ferry directory
def gtfs_stops(archive, docks):
    names = json.loads((DATA / "wsf-core.json").read_text())["terminals"]
    stops = {row["stop_id"]: row for row in table(archive, "stops")}
    points = {}
    # verify the shared stop ids by name
    for terminal in docks:
        row = stops[terminal]
        # require review when the feed changes identifiers
        if row["stop_name"].strip() != names[terminal]["name"].strip():
            raise ValueError(f"GTFS stop name mismatch for terminal {terminal}")
        points[terminal] = (float(row["stop_lon"]), float(row["stop_lat"]))
    return points


# assemble currently scheduled source paths
def gtfs_paths(archive, points, pairs, date):
    service = table(archive, "calendar")
    service_ids = {row["service_id"] for row in service if row["end_date"] >= date}
    trips = {
        row["trip_id"]: row["shape_id"]
        for row in table(archive, "trips")
        if row["service_id"] in service_ids
    }
    trip_stops = {trip: [] for trip in trips}
    # collect only current and upcoming trip patterns
    for row in table(archive, "stop_times"):
        stops = trip_stops.get(row["trip_id"])
        # historical trips carry no geometry authority
        if stops is not None:
            stops.append((int(row["stop_sequence"]), row["stop_id"]))
    shapes = {}
    # sequence the vertices by the supplied position
    for row in table(archive, "shapes"):
        shapes.setdefault(row["shape_id"], []).append(
            (
                int(row["shape_pt_sequence"]),
                (float(row["shape_pt_lon"]), float(row["shape_pt_lat"])),
            )
        )
    patterns = sorted(
        {
            (trips[trip], tuple(stop for _, stop in sorted(stops)))
            for trip, stops in trip_stops.items()
        }
    )
    crossings = {key: {} for key in pairs}
    # retain each distinct scheduled subpath
    for shape, stops in patterns:
        relevant = [
            (pair_key(left, right), left, right)
            for left, right in combinations(stops, 2)
            if left != right and left in points and right in points
        ]
        relevant = [item for item in relevant if item[0] in crossings]
        # skip unserved or unrelated trips
        if not relevant:
            continue
        line = tuple(point for _, point in sorted(shapes[shape]))
        # locate stops on their actual ordered path
        positions = {
            stop: min(
                range(len(line)), key=lambda index: meters(points[stop], line[index])
            )
            for stop in stops
            if stop in points
        }
        # clip each selected crossing to its own endpoints
        for key, left, right in relevant:
            start, end = positions[left], positions[right]
            # defer the obsolete mukilteo path to the reviewed gis source
            if key == "5:14" and (
                meters(points[left], line[start]) > MAX_ENDPOINT_METERS
                or meters(points[right], line[end]) > MAX_ENDPOINT_METERS
            ):
                continue
            # fail closed on mismatched or unordered stops
            if start >= end or any(
                meters(points[stop], line[index]) > MAX_ENDPOINT_METERS
                for stop, index in ((left, start), (right, end))
            ):
                raise ValueError(f"GTFS shape {shape} cannot establish crossing {key}")
            path = line[start : end + 1]
            # normalize opposite directions into a single geometry
            if int(left) > int(right):
                path = path[::-1]
            crossings[key].setdefault(path, set()).add(f"gtfs:{shape}")
    return crossings


# resolve the documented terminal footprint in nws
def point_lookup(point):
    lon, lat = point
    url = f"{NWS_URL}/points/{lat:.4f},{lon:.4f}"
    raw = download(url)
    return json.loads(raw)["properties"], source(url, raw)


# read a usable nws polygon
def polygons(geometry):
    # normalize the nesting for each supported geometry
    if geometry["type"] == "Polygon":
        return [geometry["coordinates"]]
    if geometry["type"] == "MultiPolygon":
        return geometry["coordinates"]
    raise ValueError(f"unsupported boundary geometry {geometry['type']}")


# test a point against one ring
def in_ring(point, ring):
    x, y = point
    inside = False
    # intersect a horizontal ray
    for (ax, ay), (bx, by) in pairwise(ring):
        # ignore edges outside the ray
        if (ay > y) != (by > y) and x < (bx - ax) * (y - ay) / (by - ay) + ax:
            inside = not inside
    return inside


# respect polygon holes
def in_polygon(point, rings):
    return in_ring(point, rings[0]) and not any(
        in_ring(point, ring) for ring in rings[1:]
    )


# compute segment orientation
def orientation(a, b, p):
    return (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])


# include contact along the boundary
def segments_touch(a, b, c, d):
    # reject disjoint bounding boxes
    if any(
        max(min(a[axis], b[axis]), min(c[axis], d[axis]))
        > min(max(a[axis], b[axis]), max(c[axis], d[axis]))
        for axis in (0, 1)
    ):
        return False
    return (
        orientation(a, b, c) * orientation(a, b, d) <= 0
        and orientation(c, d, a) * orientation(c, d, b) <= 0
    )


# join a ferry line to a forecast boundary
def line_hits(path, rings):
    # cover paths contained entirely within a zone
    if any(in_polygon(point, rings) for point in path):
        return True
    return any(
        segments_touch(a, b, c, d)
        for a, b in pairwise(path)
        for ring in rings
        for c, d in pairwise(ring)
    )


# preserve the reviewed current route exception
def mukilteo_path(crossings, docks):
    raw = download(MUKILTEO_PATH)
    (feature,) = json.loads(raw)["features"]
    # check the exact official feature
    if (
        feature["properties"]["OBJECTID"] != 32
        or feature["geometry"]["type"] != "LineString"
    ):
        raise ValueError("Mukilteo GIS crossing feature changed")
    path = tuple(
        tuple(round(v, 6) for v in point)
        for point in feature["geometry"]["coordinates"]
    )
    # require the current berth at both ends
    if (
        meters(path[0], docks["14"]) > MAX_ENDPOINT_METERS
        or meters(path[-1], docks["5"]) > MAX_ENDPOINT_METERS
    ):
        raise ValueError(
            "Mukilteo GIS crossing no longer aligns with the canonical terminals"
        )
    crossings["5:14"].setdefault(path[::-1], set()).add("wsdot-gis:32")
    return source(MUKILTEO_PATH, raw, featureId=32)


# generate and verify geographic memberships
def build(pairs, docks):
    local_now = datetime.now(ZoneInfo("America/Los_Angeles"))
    raw = download(GTFS_URL)
    with ZipFile(BytesIO(raw)) as archive:
        stops = gtfs_stops(archive, docks)
        crossings = gtfs_paths(archive, stops, pairs, local_now.strftime("%Y%m%d"))
        service_dates = table(archive, "calendar")
    sources = {
        "capturedAt": local_now.isoformat(timespec="seconds"),
        "canonicalSha256": canonical_digest(pairs, docks),
        "gtfs": source(
            GTFS_URL,
            raw,
            firstService=min(row["start_date"] for row in service_dates),
            lastService=max(row["end_date"] for row in service_dates),
        ),
        "marineDirectory": "https://www.weather.gov/marine/sewmz",
        "zones": {},
    }
    # use the gis feature only for the obsolete feed shape
    if not crossings["5:14"]:
        sources["mukilteoCrossing"] = mukilteo_path(crossings, docks)

    zones = {}

    # load a typed boundary once per generation
    def load_zone(url):
        # keep fire and forecast boundaries distinct even for identical codes
        if url not in zones:
            zone_raw = download(url)
            feature = json.loads(zone_raw)
            props = feature["properties"]
            zones[url] = polygons(feature["geometry"])
            sources["zones"][url.removeprefix(f"{NWS_URL}/zones/")] = source(
                url,
                zone_raw,
                effectiveAt=props.get("effectiveDate"),
            )
        return zones[url]

    terminals = {}
    # verify zone membership at one common land anchor per terminal
    for terminal, dock in docks.items():
        point = dock
        props, observation = point_lookup(point)
        anchor_source = "canonical terminal"
        # use the transit waiting point for a water-based berth
        if not props.get("county"):
            point = MUKILTEO_LAND if terminal == "14" else stops[terminal]
            anchor_source = MUKILTEO_SITE if terminal == "14" else GTFS_URL
            props, observation = point_lookup(point)
        urls = [
            props.get(field) for field in ("county", "forecastZone", "fireWeatherZone")
        ]
        # reject unresolved land geography
        if not all(
            url
            and re.fullmatch(
                r"https://api\.weather\.gov/zones/(county|forecast|fire)/WA[CZ]\d{3}",
                url,
            )
            for url in urls
        ):
            raise ValueError(
                f"NWS did not establish land geography for terminal {terminal}"
            )
        # check the actual land point in the same published boundaries
        for url in urls:
            # reject coastal points on the wrong side of a zone boundary
            if not any(in_polygon(point, rings) for rings in load_zone(url)):
                raise ValueError(f"terminal {terminal} does not align with {url}")
        entry = {
            "ugc": sorted({url.rsplit("/", 1)[1] for url in urls}),
            "pointLookup": observation,
        }
        # retain only necessary land point exceptions
        if point != dock:
            entry.update(landPoint=point, anchorSource=anchor_source)
        terminals[terminal] = entry

    marine = {
        zone: load_zone(f"{NWS_URL}/zones/forecast/{zone}") for zone in MARINE_IDS
    }
    pair_data = {}
    # match official paths against all local marine polygons
    for key, paths in crossings.items():
        # every currently served domestic pair needs reviewed paths
        if not paths:
            raise ValueError(f"no reviewed domestic ferry path for {key}")
        matches = [
            zone
            for zone, features in marine.items()
            if any(line_hits(path, rings) for path in paths for rings in features)
        ]
        pair_data[key] = {
            "coverage": "reviewed",
            "paths": sorted(paths),
            "marineZones": matches,
            "shapeIds": sorted({shape for ids in paths.values() for shape in ids}),
        }
    return {
        "version": 1,
        "sources": sources,
        "terminals": terminals,
        "pairs": pair_data,
    }


# check finite geographic coordinates
def is_point(value):
    return (
        isinstance(value, (tuple, list))
        and len(value) == 2
        and all(
            type(coordinate) in (int, float) and isfinite(coordinate)
            for coordinate in value
        )
        and -125 < value[0] < -121
        and 46 < value[1] < 50
    )


# validate the checked-in artifact without network access
def validate(artifact, pairs, docks):
    if artifact["version"] != 1 or artifact["sources"][
        "canonicalSha256"
    ] != canonical_digest(pairs, docks):
        raise ValueError(
            "artifact needs regeneration after canonical geography changed"
        )
    if set(artifact["terminals"]) != set(docks) or set(artifact["pairs"]) != set(pairs):
        raise ValueError("artifact does not cover the canonical ferry route inventory")
    # check land anchors and lookup provenance
    for terminal, entry in artifact["terminals"].items():
        point = entry.get("landPoint", docks[terminal])
        ugc = entry["ugc"]
        if (
            not is_point(point)
            or meters(point, docks[terminal]) > MAX_LAND_OFFSET_METERS
        ):
            raise ValueError(f"invalid land point for terminal {terminal}")
        if not any(code.startswith("WAC") for code in ugc) or not any(
            code.startswith("WAZ") for code in ugc
        ):
            raise ValueError(f"incomplete land zone coverage for {terminal}")
        if ugc != sorted(set(ugc)) or any(
            not re.fullmatch(r"WA[CZ]\d{3}", code) for code in ugc
        ):
            raise ValueError(f"invalid land zone identifiers for {terminal}")
    # check each path stays aligned with its selected endpoints
    for key, entry in artifact["pairs"].items():
        left, right = key.split(":")
        zones = entry["marineZones"]
        if (
            entry["coverage"] != "reviewed"
            or not entry["paths"]
            or not entry["shapeIds"]
            or not zones
            or zones != sorted(set(zones))
            or set(zones).difference(MARINE_IDS)
        ):
            raise ValueError(f"incomplete crossing coverage for {key}")
        for path in entry["paths"]:
            if (
                len(path) < 2
                or not all(map(is_point, path))
                or meters(path[0], docks[left]) > MAX_DOCK_ALIGNMENT_METERS
                or meters(path[-1], docks[right]) > MAX_DOCK_ALIGNMENT_METERS
            ):
                raise ValueError(f"invalid path for {key}")


# atomically publish the verified public data
def write_artifact(artifact):
    with TemporaryDirectory(dir=DATA) as directory:
        temporary = Path(directory) / OUTPUT.name
        temporary.write_text(encode(artifact), encoding="utf-8")
        temporary.chmod(0o644)
        temporary.replace(OUTPUT)


# maintain the pinned geography
def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "--write", action="store_true", help="fetch and pin official sources"
    )
    mode.add_argument("--check", action="store_true", help="verify pinned data offline")
    args = parser.parse_args()
    pairs, docks = canonical_geography()
    artifact = build(pairs, docks) if args.write else json.loads(OUTPUT.read_text())
    validate(artifact, pairs, docks)
    # write only after the complete catalog validates
    if args.write:
        write_artifact(artifact)
    print(
        f"NWS geography verified for {len(docks)} terminals and {len(pairs)} domestic crossing pairs"
    )


if __name__ == "__main__":
    main()
