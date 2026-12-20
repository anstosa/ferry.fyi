"""Native-scale camera image preprocessing for vision-model requests."""

from __future__ import annotations

import base64
import colorsys
import hashlib
import io
import json
import math
import re
from collections.abc import Iterable
from dataclasses import dataclass
from operator import attrgetter

from PIL import (
    Image,
    ImageChops,
    ImageDraw,
    ImageFilter,
    PngImagePlugin,
    UnidentifiedImageError,
)

MAX_IMAGE_BYTES = 10 * 1024 * 1024
MAX_IMAGE_PIXELS = 20_000_000
_FINGERPRINT_VERSION = "ferry-fyi-camera-fingerprint-v3-overlap-outlines"
_MAX_PACKED_SECTIONS = 128
_MAX_COMPONENT_RUNS = 100_000
_MAX_PACKING_WIDTHS = 64
_MAX_PACKING_MASK_PIXELS = 4 * MAX_IMAGE_PIXELS
_FOREGROUND_RUN = re.compile(b"\xff+")
_REVIEW_DIGEST = re.compile(r"[0-9a-f]{64}")
_MAX_REVIEW_MASK_PIXELS = 4_000_000
_MAX_REVIEW_CONTOUR_EDGES = 100_000
_MAX_REVIEW_CONTOUR_VERTICES = 16_384
_MAX_REVIEW_CONTOUR_RINGS = 512
_MAX_REVIEW_PNG_BYTES = 1024 * 1024
_REVIEW_CONTOUR_TOLERANCE = 1.0

Point = tuple[int, int]


# normalized annotated area
@dataclass(frozen=True, kw_only=True, slots=True)
class CameraArea:
    area_id: str
    label: str
    polygon: tuple[tuple[float, float], ...]


# validated preprocessing configuration
@dataclass(frozen=True, kw_only=True, slots=True)
class CameraAreas:
    allowed: tuple[CameraArea, ...]
    excluded: tuple[CameraArea, ...]
    frame_size: tuple[int, int] | None


# serialized preprocessing response
@dataclass(frozen=True, kw_only=True, slots=True)
class PreparedCameraImage:
    image_base64: str
    fingerprint: str
    width: int
    height: int
    source_width: int
    source_height: int
    rotation_degrees: float
    lane_ids: tuple[str, ...]
    sections: tuple[dict[str, object], ...]

    # response conversion
    def as_dict(self) -> dict[str, object]:
        return {
            "imageBase64": self.image_base64,
            "fingerprint": self.fingerprint,
            "width": self.width,
            "height": self.height,
            "sourceWidth": self.source_width,
            "sourceHeight": self.source_height,
            "rotationDegrees": self.rotation_degrees,
            "laneIds": list(self.lane_ids),
            "sections": list(self.sections),
        }


# retain one native-scale component and its original lane membership
@dataclass(frozen=True, kw_only=True, slots=True)
class _PreparedSection:
    source_bounds: tuple[int, int, int, int]
    image: Image.Image
    mask: Image.Image
    lane_masks: tuple[tuple[int, Image.Image], ...]
    rotation_degrees: float
    crop_bounds: tuple[int, int, int, int]


# retain only the selected display candidate's real pixels and masks
@dataclass(frozen=True, kw_only=True, slots=True)
class _ReviewPanel:
    image: Image.Image
    lane_masks: tuple[Image.Image, ...]


# keep the inferred png layout and optional review inputs together
@dataclass(frozen=True, kw_only=True, slots=True)
class _PreparedLayout:
    annotated: Image.Image
    annotations: list[dict[str, object]]
    sections: tuple[dict[str, object], ...]
    rotation_degrees: float
    review_panel: _ReviewPanel | None


# request validation error
class CameraPreparationError(ValueError):
    # error setup
    def __init__(self, detail: str, status_code: int = 400) -> None:
        super().__init__(detail)
        self.detail = detail
        self.status_code = status_code


# require a non-empty bounded identifier
def _parse_identifier(value: object, field_name: str) -> str:
    # string guard
    if not isinstance(value, str) or not value.strip():
        raise CameraPreparationError(f"{field_name} must be a non-empty string")
    identifier = value.strip()
    # size guard
    if len(identifier) > 256:
        raise CameraPreparationError(f"{field_name} must be at most 256 characters")
    return identifier


# validate one normalized polygon
def _parse_polygon(value: object) -> tuple[tuple[float, float], ...]:
    # collection guard
    if not isinstance(value, list) or len(value) < 3:
        raise CameraPreparationError("polygons must contain at least three points")
    points: list[tuple[float, float]] = []
    # point validation
    for point in value:
        # point shape guard
        if not isinstance(point, list) or len(point) != 2:
            raise CameraPreparationError("polygon points must be numeric [x, y] pairs")
        x_value, y_value = point
        # numeric guard
        if (
            isinstance(x_value, bool)
            or isinstance(y_value, bool)
            or not isinstance(x_value, (int, float))
            or not isinstance(y_value, (int, float))
        ):
            raise CameraPreparationError("polygon points must be numeric [x, y] pairs")
        x = float(x_value)
        y = float(y_value)
        # finite guard
        if not math.isfinite(x) or not math.isfinite(y):
            raise CameraPreparationError("polygon points must be finite")
        # normalized guard
        if x < 0.0 or x > 1.0 or y < 0.0 or y > 1.0:
            raise CameraPreparationError(
                "polygon points must be normalized between 0 and 1"
            )
        points.append((x, y))
    # distinct-point guard
    if len(set(points)) < 3:
        raise CameraPreparationError(
            "polygons must contain at least three distinct points"
        )
    signed_twice_area = 0.0
    # polygon-area scan
    for index, point in enumerate(points):
        next_point = points[(index + 1) % len(points)]
        signed_twice_area += (point[0] * next_point[1]) - (next_point[0] * point[1])
    # nonzero-area guard
    if math.isclose(signed_twice_area, 0.0, abs_tol=1e-12):
        raise CameraPreparationError("polygons must enclose a nonzero area")
    return tuple(points)


# parse one annotated area
def _parse_area(value: object, field_name: str, require_identity: bool) -> CameraArea:
    # object guard
    if not isinstance(value, dict):
        raise CameraPreparationError(f"{field_name} entries must be objects")
    raw_id = value.get("id")
    raw_label = value.get("label", raw_id)
    # allowed identity guard
    if require_identity:
        area_id = _parse_identifier(raw_id, f"{field_name} id")
        label = _parse_identifier(raw_label, f"{field_name} label")
    else:
        # optional exclusion identity
        area_id = str(raw_id).strip() if isinstance(raw_id, str) else ""
        # optional exclusion label
        label = str(raw_label).strip() if isinstance(raw_label, str) else area_id
    polygon = _parse_polygon(value.get("polygon"))
    return CameraArea(area_id=area_id, label=label, polygon=polygon)


# parse the detection-area header
def parse_camera_areas(header: str | None) -> CameraAreas:
    # required-header guard
    if header is None:
        raise CameraPreparationError("X-Detection-Areas header is required")
    # json guard
    try:
        payload = json.loads(header)
    except json.JSONDecodeError as error:
        raise CameraPreparationError(
            f"invalid X-Detection-Areas header: {error.msg}"
        ) from error
    # object guard
    if not isinstance(payload, dict):
        raise CameraPreparationError(
            "invalid X-Detection-Areas header: expected an object"
        )
    allowed_values = payload.get("allowedAreas")
    excluded_values = payload.get("excludedAreas", [])
    # collection guard
    if not isinstance(allowed_values, list) or not isinstance(excluded_values, list):
        raise CameraPreparationError("detection areas must be arrays")
    # allowed-area guard
    if not allowed_values:
        raise CameraPreparationError("at least one allowed area is required")
    allowed: list[CameraArea] = []
    # allowed-area parse
    for value in allowed_values:
        allowed.append(_parse_area(value, "allowedAreas", require_identity=True))
    excluded: list[CameraArea] = []
    # excluded-area parse
    for value in excluded_values:
        excluded.append(_parse_area(value, "excludedAreas", require_identity=False))
    # allowed-id inventory
    allowed_ids = [area.area_id for area in allowed]
    # duplicate-id guard
    if len(set(allowed_ids)) != len(allowed_ids):
        raise CameraPreparationError("allowed area ids must be unique")
    raw_frame_size = payload.get("frameSize")
    frame_size: tuple[int, int] | None = None
    # optional-frame validation
    if raw_frame_size is not None:
        # frame object guard
        if not isinstance(raw_frame_size, dict):
            raise CameraPreparationError("frameSize must be an object")
        frame_width = raw_frame_size.get("width")
        frame_height = raw_frame_size.get("height")
        # positive-integer guard
        if (
            isinstance(frame_width, bool)
            or isinstance(frame_height, bool)
            or not isinstance(frame_width, int)
            or not isinstance(frame_height, int)
            or frame_width <= 0
            or frame_height <= 0
        ):
            raise CameraPreparationError(
                "frameSize width and height must be positive integers"
            )
        frame_size = (frame_width, frame_height)
    return CameraAreas(
        allowed=tuple(allowed), excluded=tuple(excluded), frame_size=frame_size
    )


# decode image bytes safely
def _decode_image(
    image_bytes: bytes, max_pixels: int = MAX_IMAGE_PIXELS
) -> Image.Image:
    # empty-body guard
    if not image_bytes:
        raise CameraPreparationError("request body must contain image bytes")
    # encoded-size guard
    if len(image_bytes) > MAX_IMAGE_BYTES:
        raise CameraPreparationError(
            "request image exceeds the 10 MiB limit",
            status_code=413,
        )
    # image-decode guard
    try:
        image = Image.open(io.BytesIO(image_bytes))
    except (UnidentifiedImageError, OSError, ValueError) as error:
        raise CameraPreparationError("request body is not a supported image") from error
    width, height = image.size
    # decoded-size guard
    if width <= 0 or height <= 0 or width * height > max_pixels:
        raise CameraPreparationError(
            "decoded image dimensions are unsupported", status_code=413
        )
    # pixel-decode guard
    try:
        image.load()
    except (OSError, ValueError) as error:
        raise CameraPreparationError("request body is not a supported image") from error
    return image.convert("RGB")


# convert normalized polygon points to source pixels
def _pixel_polygon(area: CameraArea, width: int, height: int) -> list[tuple[int, int]]:
    # normalized conversion
    return [(round(x * width), round(y * height)) for x, y in area.polygon]


# render one polygon collection into a mask
def _render_area_mask(
    size: tuple[int, int],
    areas: tuple[CameraArea, ...],
    excluded: tuple[CameraArea, ...],
) -> Image.Image:
    mask = Image.new("L", size, color=0)
    draw = ImageDraw.Draw(mask)
    width, height = size
    # inclusion pass
    for area in areas:
        draw.polygon(_pixel_polygon(area, width, height), fill=255)
    # exclusion pass
    for area in excluded:
        draw.polygon(_pixel_polygon(area, width, height), fill=0)
    return mask


# calculate the convex hull of mask pixel-square corners
def _mask_convex_hull(mask: Image.Image) -> list[tuple[int, int]]:
    width, height = mask.size
    pixels = mask.load()
    boundary_points: set[tuple[int, int]] = set()
    # row extrema scan
    for y in range(height):
        left: int | None = None
        right: int | None = None
        # selected-pixel scan
        for x in range(width):
            # selected-pixel branch
            if pixels[x, y]:
                # first-pixel branch
                if left is None:
                    left = x
                right = x
        # empty-row branch
        if left is None or right is None:
            continue
        boundary_points.update(
            {
                (left, y),
                (left, y + 1),
                (right + 1, y),
                (right + 1, y + 1),
            }
        )
    points = sorted(boundary_points)
    # degenerate guard
    if len(points) <= 1:
        return points

    # turn direction
    def cross(
        origin: tuple[int, int],
        first: tuple[int, int],
        second: tuple[int, int],
    ) -> int:
        return (first[0] - origin[0]) * (second[1] - origin[1]) - (
            first[1] - origin[1]
        ) * (second[0] - origin[0])

    lower: list[tuple[int, int]] = []
    # lower-hull pass
    for point in points:
        # remove clockwise turns
        while len(lower) >= 2 and cross(lower[-2], lower[-1], point) <= 0:
            lower.pop()
        lower.append(point)
    upper: list[tuple[int, int]] = []
    # upper-hull pass
    for point in reversed(points):
        # remove clockwise turns
        while len(upper) >= 2 and cross(upper[-2], upper[-1], point) <= 0:
            upper.pop()
        upper.append(point)
    return lower[:-1] + upper[:-1]


# normalize equivalent rectangle rotations
def _normalize_rotation(angle: float) -> float:
    normalized = ((angle + 45.0) % 90.0) - 45.0
    # negative-zero guard
    if math.isclose(normalized, 0.0, abs_tol=1e-10):
        return 0.0
    return normalized


# find the minimum-area native-scale mask rotation
def _minimum_area_rotation(
    mask: Image.Image,
) -> tuple[float, tuple[int, int, int, int]]:
    hull = _mask_convex_hull(mask)
    candidates = {0.0}
    # hull-edge candidates
    for index, point in enumerate(hull):
        next_point = hull[(index + 1) % len(hull)]
        edge_angle = math.degrees(
            math.atan2(next_point[1] - point[1], next_point[0] - point[0])
        )
        # image-coordinate slopes align under positive pillow rotations
        candidates.add(round(_normalize_rotation(edge_angle), 10))
    best: tuple[int, float, float, tuple[int, int, int, int]] | None = None
    # candidate measurement
    for angle in sorted(candidates):
        rotated_mask = mask.rotate(
            angle,
            resample=Image.Resampling.NEAREST,
            expand=True,
            fillcolor=0,
        )
        bbox = rotated_mask.getbbox()
        # empty-rotation guard
        if bbox is None:
            continue
        area = (bbox[2] - bbox[0]) * (bbox[3] - bbox[1])
        candidate = (area, abs(angle), angle, bbox)
        # minimum-area selection
        if best is None or candidate < best:
            best = candidate
    # impossible-mask guard
    if best is None:
        raise CameraPreparationError("allowed areas select no source pixels")
    return best[2], best[3]


# canonicalize polygon identity
def _canonical_polygon(
    polygon: tuple[tuple[float, float], ...],
) -> tuple[tuple[float, float], ...]:
    variants: list[tuple[tuple[float, float], ...]] = []
    orientations = (polygon, tuple(reversed(polygon)))
    # winding pass
    for orientation in orientations:
        # starting-vertex pass
        for offset in range(len(orientation)):
            variants.append(orientation[offset:] + orientation[:offset])
    return min(variants)


# build a canonical countable-pixel fingerprint
def _fingerprint(image: Image.Image, mask: Image.Image, areas: CameraAreas) -> str:
    digest = hashlib.sha256()
    digest.update(_FINGERPRINT_VERSION.encode("ascii"))
    digest.update(image.width.to_bytes(4, "big"))
    digest.update(image.height.to_bytes(4, "big"))
    # label-independent geometry inventory
    canonical_allowed: list[dict[str, object]] = []
    # allowed-area canonicalization
    for area in sorted(areas.allowed, key=attrgetter("area_id")):
        canonical_allowed.append(
            {
                "id": area.area_id,
                "polygon": _canonical_polygon(area.polygon),
            }
        )
    canonical_excluded_polygons: list[tuple[tuple[float, float], ...]] = []
    # excluded-area canonicalization
    for area in areas.excluded:
        canonical_excluded_polygons.append(_canonical_polygon(area.polygon))
    canonical_excluded_polygons.sort()
    canonical_excluded: list[dict[str, object]] = []
    # excluded-area serialization
    for polygon in canonical_excluded_polygons:
        canonical_excluded.append({"polygon": polygon})
    canonical_config = {
        "allowedAreas": canonical_allowed,
        "excludedAreas": canonical_excluded,
    }
    digest.update(
        json.dumps(
            canonical_config,
            sort_keys=True,
            separators=(",", ":"),
            ensure_ascii=True,
        ).encode("ascii")
    )
    digest.update(mask.tobytes())
    masked_image = Image.new("RGB", image.size, color="black")
    masked_image.paste(image, mask=mask)
    digest.update(masked_image.tobytes())
    return digest.hexdigest()


# expose lane edges hidden inside the combined target mask
def _lane_annotation_edges(
    padded_lane: Image.Image,
    padded_combined: Image.Image,
) -> tuple[Image.Image, Image.Image]:
    outer_edge = ImageChops.subtract(
        padded_lane.filter(ImageFilter.MaxFilter(3)), padded_combined
    )
    inner_edge = ImageChops.subtract(
        padded_lane, padded_lane.filter(ImageFilter.MinFilter(3))
    )
    other_target = ImageChops.subtract(padded_combined, padded_lane)
    concealed_edge = ImageChops.multiply(
        inner_edge, other_target.filter(ImageFilter.MaxFilter(3))
    )
    outer_neighborhood = outer_edge.filter(ImageFilter.MaxFilter(3))
    concealed_edge = ImageChops.subtract(concealed_edge, outer_neighborhood)
    return ImageChops.lighter(outer_edge, concealed_edge), outer_edge


# select one deterministic color stripe from coincident edge pixels
def _coincident_edge_stripe(
    overlap: Image.Image,
    prior_edge_counts: Image.Image,
) -> Image.Image:
    stripe = Image.new("L", overlap.size, color=0)
    draw = ImageDraw.Draw(stripe)
    pixels = overlap.tobytes()
    counts = prior_edge_counts.load()
    positions: dict[int, int] = {}
    # cycle colors across actual edge pixels regardless of line direction
    for y in range(overlap.height):
        offset = y * overlap.width
        # visit only foreground runs in the sparse boundary mask
        for match in _FOREGROUND_RUN.finditer(
            pixels, offset, offset + overlap.width
        ):
            left, right = match.start() - offset, match.end() - offset
            # retain a local slot among colors already sharing each pixel
            for x in range(left, right):
                prior_count = counts[x, y]
                position = positions.get(prior_count, 0)
                # incremental slots preserve every earlier exact-match color
                if position % (prior_count + 1) == prior_count:
                    draw.point((x, y), fill=255)
                positions[prior_count] = position + 1
    return stripe


# preserve lane identity with only minimal native boundary ink
def _annotate_lanes(
    image: Image.Image,
    combined_mask: Image.Image,
    lane_masks: Iterable[Image.Image],
    areas: tuple[CameraArea, ...],
) -> tuple[Image.Image, list[dict[str, object]]]:
    panel_size = (image.width + 2, image.height + 2)
    # bound padding before allocating a larger native-scale canvas
    if panel_size[0] * panel_size[1] > MAX_IMAGE_PIXELS or max(panel_size) > 20_000:
        raise CameraPreparationError(
            "annotated image dimensions are unsupported", status_code=413
        )
    panel = Image.new("RGB", panel_size, color="black")
    panel.paste(image, (1, 1))
    padded_combined = Image.new("L", panel_size, color=0)
    padded_combined.paste(combined_mask, (1, 1))
    annotations: list[dict[str, object]] = []
    legend_labels: list[str] = []
    needs_coordinates = False
    painted_edges = Image.new("L", panel_size, color=0)
    edge_counts = Image.new("L", panel_size, color=0)
    # reserve a unique outline and legend color for every supplied section
    for index, (area, lane_mask) in enumerate(zip(areas, lane_masks, strict=True)):
        padded_lane = Image.new("L", panel_size, color=0)
        padded_lane.paste(lane_mask, (1, 1))
        lane_bbox = padded_lane.getbbox()
        # a fully excluded section has no reliable image-to-id mapping
        if lane_bbox is None:
            raise CameraPreparationError("lane area selects no countable source pixels")
        color = tuple(
            round(channel * 255)
            for channel in colorsys.hsv_to_rgb(index / len(areas), 0.75, 1)
        )
        annotation_edge, outer_edge = _lane_annotation_edges(
            padded_lane, padded_combined
        )
        unique_edge = ImageChops.subtract(annotation_edge, painted_edges)
        panel.paste(Image.new("RGB", panel_size, color=color), mask=unique_edge)
        coincident_edge = ImageChops.multiply(annotation_edge, painted_edges)
        visible_edge = unique_edge.getbbox() is not None
        # alternate colors when lane boundaries occupy the same native pixels
        if coincident_edge.getbbox() is not None:
            stripe = _coincident_edge_stripe(coincident_edge, edge_counts)
            panel.paste(Image.new("RGB", panel_size, color=color), mask=stripe)
            visible_edge = visible_edge or stripe.getbbox() is not None
        painted_edges = ImageChops.lighter(painted_edges, annotation_edge)
        edge_increment = annotation_edge.point(lambda value: 1 if value else 0)
        edge_counts = ImageChops.add(edge_counts, edge_increment)
        marker = str(index + 1)
        legend_label = marker
        # interior or overlapping sections need an explicit positional fallback
        if outer_edge.getbbox() is None or not visible_edge:
            legend_label += " [" + ",".join(str(value) for value in lane_bbox) + "]"
            needs_coordinates = True
        legend_labels.append(legend_label)
        annotations.append(
            {
                "marker": marker,
                "laneId": area.area_id,
                "label": area.label,
                "colorRgb": color,
                "transformedBounds": lane_bbox,
            }
        )
    measure = ImageDraw.Draw(panel)
    label_bounds = [measure.textbbox((0, 0), label) for label in legend_labels]
    cell_width = max(bounds[2] for bounds in label_bounds) + 16
    cell_height = max(bounds[3] for bounds in label_bounds) + 4
    caption = "bounds [x0,y0,x1,y1]" if needs_coordinates else ""
    caption_bounds = measure.textbbox((0, 0), caption)
    caption_height = caption_bounds[3] + 4 if caption else 0
    width = max(panel.width, cell_width, caption_bounds[2] + 4)
    columns = max(1, min(len(areas), width // cell_width))
    rows = math.ceil(len(areas) / columns)
    height = panel.height + caption_height + rows * cell_height + 4
    # reject annotation amplification rather than downsampling countable pixels
    if width * height > MAX_IMAGE_PIXELS or max(width, height) > 20_000:
        raise CameraPreparationError(
            "annotated image dimensions are unsupported", status_code=413
        )
    annotated = Image.new("RGB", (width, height), color="black")
    annotated.paste(panel)
    draw = ImageDraw.Draw(annotated)
    # explain positional entries only when an outline cannot identify an interior region
    if caption:
        draw.text((2, panel.height + 2), caption, fill="white")
    # every numeric marker is visibly rendered in the non-target legend
    for index, (annotation, legend_label) in enumerate(
        zip(annotations, legend_labels, strict=True)
    ):
        x = (index % columns) * cell_width
        y = panel.height + caption_height + (index // columns) * cell_height + 2
        color = annotation["colorRgb"]
        draw.rectangle((x + 2, y + 2, x + 8, y + 8), fill=color)
        marker_position = (x + 12, y + 2)
        draw.text(marker_position, legend_label, fill=color)
        annotation["markerPosition"] = marker_position
        annotation["legendBounds"] = (x, y, x + cell_width, y + cell_height)
    return annotated, annotations


# retain pre-ink pixels only for an authorized review replay
def _render_layout(
    image: Image.Image,
    mask: Image.Image,
    lane_masks: Iterable[Image.Image],
    areas: tuple[CameraArea, ...],
    sections: tuple[dict[str, object], ...],
    rotation_degrees: float,
    review: bool,
) -> _PreparedLayout:
    review_panel = None
    # keep normal common-crop masks streaming one lane at a time
    if review:
        review_panel = _ReviewPanel(image=image, lane_masks=tuple(lane_masks))
        lane_masks = review_panel.lane_masks
    annotated, annotations = _annotate_lanes(image, mask, lane_masks, areas)
    return _PreparedLayout(
        annotated=annotated,
        annotations=annotations,
        sections=sections,
        rotation_degrees=rotation_degrees,
        review_panel=review_panel,
    )


# encode the prepared PNG with lane identity metadata
def _encode_png(
    image: Image.Image,
    camera_id: str,
    annotations: list[dict[str, object]],
    rotation_degrees: float,
    sections: tuple[dict[str, object], ...],
) -> str:
    metadata = PngImagePlugin.PngInfo()
    metadata.add_text("cameraId", camera_id)
    metadata.add_text(
        "laneAnnotations",
        json.dumps(annotations, separators=(",", ":"), ensure_ascii=True),
    )
    metadata.add_text("rotationDegrees", str(rotation_degrees))
    metadata.add_text("layoutVersion", "independent-sections-v1")
    metadata.add_text("sections", json.dumps(sections, separators=(",", ":")))
    buffer = io.BytesIO()
    image.save(buffer, format="PNG", pnginfo=metadata, optimize=True)
    return base64.b64encode(buffer.getvalue()).decode("ascii")


# preserve identical native-scale transforms for combined and lane identity masks
def _rotate_crop_mask(
    mask: Image.Image,
    rotation_degrees: float,
    crop_bbox: tuple[int, int, int, int],
) -> Image.Image:
    return mask.rotate(
        rotation_degrees,
        resample=Image.Resampling.NEAREST,
        expand=True,
        fillcolor=0,
    ).crop(crop_bbox)


# discover eight-connected pixel spans without retaining one object per pixel
def _connected_sections(
    mask: Image.Image,
) -> list[tuple[tuple[int, int, int, int], list[tuple[int, int, int]]]] | None:
    pixels = mask.tobytes()
    parents: list[int] = []
    runs: list[tuple[int, int, int, int]] = []
    previous: list[tuple[int, int, int]] = []

    # collapse equivalent run labels with deterministic path compression
    def root(label: int) -> int:
        # follow only parent labels created by this scan
        while parents[label] != label:
            parents[label] = parents[parents[label]]
            label = parents[label]
        return label

    # connect neighboring spans including diagonal pixel contact
    for y in range(mask.height):
        current: list[tuple[int, int, int]] = []
        offset = y * mask.width
        previous_index = 0
        # scan binary foreground runs in native code
        for match in _FOREGROUND_RUN.finditer(pixels, offset, offset + mask.width):
            left, right = match.start() - offset, match.end() - offset
            # discard rows that end before diagonal adjacency is possible
            while previous_index < len(previous) and previous[previous_index][1] < left:
                previous_index += 1
            label = len(parents)
            parents.append(label)
            neighbor = previous_index
            # union every connected span in the preceding row
            while neighbor < len(previous) and previous[neighbor][0] <= right:
                parent = root(previous[neighbor][2])
                current_root = root(label)
                parents[max(parent, current_root)] = min(parent, current_root)
                neighbor += 1
            current.append((left, right, label))
            runs.append((y, left, right, label))
            # retain the common crop for pathological fragmentation
            if len(runs) > _MAX_COMPONENT_RUNS:
                return None
        previous = current
    groups: dict[int, list[tuple[int, int, int]]] = {}
    # resolve merged labels only after all rows have been visited
    for y, left, right, label in runs:
        groups.setdefault(root(label), []).append((y, left, right))
    # bound optimization without rejecting a previously supported source
    if len(groups) > _MAX_PACKED_SECTIONS:
        return None
    components = []
    # retain source bounds and spans in stable source order
    for spans in groups.values():
        bounds = (
            min(left for _, left, _ in spans),
            spans[0][0],
            max(right for _, _, right in spans),
            spans[-1][0] + 1,
        )
        components.append((bounds, spans))
    return sorted(components, key=lambda item: (item[0][1], item[0][0], item[0]))


# apply an identical crop and native-scale rotation to pixels and identity masks
def _prepare_section(
    image: Image.Image,
    mask: Image.Image,
    lane_masks: tuple[tuple[int, Image.Image], ...],
    source_bounds: tuple[int, int, int, int],
) -> _PreparedSection:
    rotation, bounds = _minimum_area_rotation(mask)
    masked = Image.new("RGB", image.size, color="black")
    masked.paste(image, mask=mask)
    rotated = masked.rotate(
        rotation, resample=Image.Resampling.BICUBIC, expand=True, fillcolor="black"
    ).crop(bounds)
    rotated_mask = _rotate_crop_mask(mask, rotation, bounds)
    prepared = Image.new("RGB", rotated.size, color="black")
    prepared.paste(rotated, mask=rotated_mask)
    return _PreparedSection(
        source_bounds=source_bounds,
        image=prepared,
        mask=rotated_mask,
        lane_masks=tuple(
            (index, _rotate_crop_mask(lane_mask, rotation, bounds))
            for index, lane_mask in lane_masks
        ),
        rotation_degrees=rotation,
        crop_bounds=bounds,
    )


# independently prepare connected regions while preserving split lane identities
def _prepare_disconnected_sections(
    image: Image.Image,
    components: list[tuple[tuple[int, int, int, int], list[tuple[int, int, int]]]],
    lane_masks: list[Image.Image],
) -> list[_PreparedSection] | None:
    work = sum(
        (bounds[2] - bounds[0]) * (bounds[3] - bounds[1]) for bounds, _ in components
    )
    # bound aggregate lane intersections before allocating any component fragments
    if work * len(lane_masks) > _MAX_PACKING_MASK_PIXELS:
        return None
    sections = []
    allocated_pixels = 0
    # prepare only bounded component rectangles
    for bounds, spans in components:
        left, top, right, bottom = bounds
        allocated_pixels += (right - left) * (bottom - top)
        # interlocking components may amplify rectangular working memory
        if allocated_pixels > MAX_IMAGE_PIXELS:
            return None
        mask = Image.new("L", (right - left, bottom - top), color=0)
        draw = ImageDraw.Draw(mask)
        # reconstruct only the connected foreground inside this source rectangle
        for y, start, end in spans:
            draw.line((start - left, y - top, end - left - 1, y - top), fill=255)
        fragments = []
        # intersect each original lane with this component before any rotation
        for index, lane_mask in enumerate(lane_masks):
            fragment = ImageChops.multiply(lane_mask.crop(bounds), mask)
            # omit lanes with no pixels in this connected region
            if fragment.getbbox() is not None:
                fragments.append((index, fragment))
        sections.append(
            _prepare_section(image.crop(bounds), mask, tuple(fragments), bounds)
        )
    return sections


# pack native rectangles into deterministic shelves with lossless quarter turns
def _section_layout(
    sections: list[_PreparedSection],
) -> tuple[tuple[int, int], list[tuple[int, int, bool]]] | None:
    rectangles = [
        (section.image.width + 2, section.image.height + 2) for section in sections
    ]
    minimum_width = max(min(size) for size in rectangles)
    total_area = sum(width * height for width, height in rectangles)
    widths = {minimum_width}
    cumulative = 0
    # include natural shelf breaks and both orientations
    for width, height in sorted(rectangles, reverse=True):
        widths.update((width, height))
        cumulative += max(width, height)
        widths.add(cumulative)
    # explore compact and elongated canvases without an unbounded search
    for factor in (0.5, 0.75, 1, 1.25, 1.5, 2):
        widths.add(math.ceil(math.sqrt(total_area) * factor))
    candidates = sorted(width for width in widths if minimum_width <= width <= 19_998)
    # evenly sample overly large candidate inventories
    if len(candidates) > _MAX_PACKING_WIDTHS:
        candidates = [
            candidates[index * (len(candidates) - 1) // (_MAX_PACKING_WIDTHS - 1)]
            for index in range(_MAX_PACKING_WIDTHS)
        ]
    orders = [
        sorted(
            range(len(sections)),
            key=lambda index: (
                -max(rectangles[index]),
                -math.prod(rectangles[index]),
                index,
            ),
        ),
        sorted(
            range(len(sections)),
            key=lambda index: (
                -math.prod(rectangles[index]),
                -max(rectangles[index]),
                index,
            ),
        ),
    ]
    best = None
    # measure both native rectangle orders at every bounded shelf width
    for order in orders:
        # candidate widths change shelf grouping but never pixel scale
        for width_limit in candidates:
            shelves: list[list[int]] = []
            placements = [(0, 0, False)] * len(sections)
            width_used = 0
            height_used = 0
            # place each component without overlapping another component rectangle
            for index in order:
                width, height = rectangles[index]
                choices = []
                # consider both orientations on each existing shelf
                for shelf_index, (_, shelf_height, used) in enumerate(shelves):
                    # transpose choices preserve every source pixel
                    for rotated, (tile_width, tile_height) in enumerate(
                        ((width, height), (height, width))
                    ):
                        # fit only inside an existing free shelf extent
                        if (
                            tile_height <= shelf_height
                            and used + tile_width <= width_limit
                        ):
                            choices.append(
                                (
                                    shelf_height - tile_height,
                                    width_limit - used - tile_width,
                                    shelf_index,
                                    bool(rotated),
                                    tile_width,
                                    tile_height,
                                )
                            )
                # use the tightest existing shelf before allocating another row
                if choices:
                    _, _, shelf_index, rotated, tile_width, tile_height = min(choices)
                    y, _, used = shelves[shelf_index]
                    x = used
                    shelves[shelf_index][2] += tile_width
                else:
                    orientations = [
                        (tile_height, tile_width, bool(rotated))
                        for rotated, (tile_width, tile_height) in enumerate(
                            ((width, height), (height, width))
                        )
                        if tile_width <= width_limit
                    ]
                    tile_height, tile_width, rotated = min(orientations)
                    x, y = 0, height_used
                    shelves.append([y, tile_height, tile_width])
                    height_used += tile_height
                placements[index] = (x + 1, y + 1, rotated)
                width_used = max(width_used, x + tile_width)
            # reject allocation amplification before creating any packed canvas
            if (
                width_used * height_used > MAX_IMAGE_PIXELS
                or max(width_used, height_used) > 19_998
            ):
                continue
            score = (
                width_used * height_used,
                max(width_used, height_used),
                height_used,
                width_used,
                placements,
            )
            # retain deterministic minimum-area shelf layout
            if best is None or score < best[0]:
                best = (score, (width_used, height_used), placements)
    return None if best is None else (best[1], best[2])


# reconstruct one packed lane panel with non-overlapping component gutters
def _pack_sections(
    sections: list[_PreparedSection],
    areas: tuple[CameraArea, ...],
    review: bool = False,
) -> _PreparedLayout | None:
    layout = _section_layout(sections)
    # retain the common crop if no bounded native-scale layout fits
    if layout is None:
        return None
    size, placements = layout
    # bound the complete packed lane-mask inventory before allocating the canvas
    if math.prod(size) * len(areas) > _MAX_PACKING_MASK_PIXELS:
        return None
    image = Image.new("RGB", size, color="black")
    mask = Image.new("L", size, color=0)
    lane_masks = [Image.new("L", size, color=0) for _ in areas]
    transforms = []
    # preserve source ordering independently from size-sorted rectangle placement
    for section, (x, y, transposed) in zip(sections, placements, strict=True):
        tile_image, tile_mask = section.image, section.mask
        fragments = section.lane_masks
        # apply only a lossless quarter turn after the independent native rotation
        if transposed:
            tile_image = tile_image.transpose(Image.Transpose.ROTATE_90)
            tile_mask = tile_mask.transpose(Image.Transpose.ROTATE_90)
            fragments = tuple(
                (index, fragment.transpose(Image.Transpose.ROTATE_90))
                for index, fragment in fragments
            )
        image.paste(tile_image, (x, y))
        mask.paste(tile_mask, (x, y))
        # component rectangles never overlap so existing lane fragments stay intact
        for index, fragment in fragments:
            lane_masks[index].paste(fragment, (x, y))
        transforms.append(
            {
                "sourceBounds": section.source_bounds,
                "packedBounds": (
                    x + 1,
                    y + 1,
                    x + tile_image.width + 1,
                    y + tile_image.height + 1,
                ),
                "rotationDegrees": round(
                    section.rotation_degrees + (90 if transposed else 0), 6
                ),
                "laneIds": [areas[index].area_id for index, _ in fragments],
            }
        )
    return _render_layout(
        image, mask, lane_masks, areas, tuple(transforms), 0.0, review
    )


# decode one camera request before processing its frozen masks
def _read_camera_request(
    image_bytes: bytes,
    detection_areas_header: str | None,
    camera_id_header: str | None,
    *,
    review: bool,
) -> tuple[str, CameraAreas, Image.Image]:
    camera_id = _parse_identifier(camera_id_header, "X-Camera-Id")
    areas = parse_camera_areas(detection_areas_header)
    max_pixels = (
        _MAX_REVIEW_MASK_PIXELS // len(areas.allowed) if review else MAX_IMAGE_PIXELS
    )
    image = _decode_image(image_bytes, max_pixels)
    source_width, source_height = image.size
    # source-geometry guard
    if areas.frame_size is not None and areas.frame_size != image.size:
        expected_width, expected_height = areas.frame_size
        raise CameraPreparationError(
            "frameSize does not match decoded image dimensions "
            f"({expected_width}x{expected_height} expected, "
            f"{source_width}x{source_height} received)"
        )
    return camera_id, areas, image


# find the exact bounded countable area before layout
def _selection_mask(image: Image.Image, areas: CameraAreas) -> Image.Image:
    combined_mask = _render_area_mask(image.size, areas.allowed, areas.excluded)
    # empty-selection guard
    if combined_mask.getbbox() is None:
        raise CameraPreparationError("allowed areas select no source pixels")
    return combined_mask


# keep inference and review on the same layout and annotation path
def _prepare_layout(
    image: Image.Image,
    areas: CameraAreas,
    combined_mask: Image.Image,
    *,
    review: bool,
) -> _PreparedLayout:
    common = _prepare_section(image, combined_mask, (), (0, 0, *image.size))
    layout = _render_layout(
        common.image,
        common.mask,
        # common-crop fallback streams lane masks instead of retaining one per lane
        (
            _rotate_crop_mask(
                _render_area_mask(image.size, (area,), areas.excluded),
                common.rotation_degrees,
                common.crop_bounds,
            )
            for area in areas.allowed
        ),
        areas.allowed,
        (
            {
                "sourceBounds": common.source_bounds,
                "packedBounds": (1, 1, common.image.width + 1, common.image.height + 1),
                "rotationDegrees": round(common.rotation_degrees, 6),
                "laneIds": [area.area_id for area in areas.allowed],
            },
        ),
        common.rotation_degrees,
        review,
    )
    del common
    components = _connected_sections(combined_mask)
    # retain legacy geometry for connected masks or bounded optimization fallbacks
    if (
        components is not None
        and len(components) > 1
        and image.width * image.height * len(areas.allowed) <= _MAX_PACKING_MASK_PIXELS
    ):
        lane_masks = [
            _render_area_mask(image.size, (area,), areas.excluded)
            for area in areas.allowed
        ]
        disconnected = _prepare_disconnected_sections(image, components, lane_masks)
        packed = None
        # fragmented masks may exceed the rectangular working-memory budget
        if disconnected is not None:
            try:
                packed = _pack_sections(disconnected, areas.allowed, review)
            except CameraPreparationError:
                # never reject an otherwise valid common crop for optional packing
                packed = None
        # legend and outline gutters must be included in the actual size saving
        if (
            packed is not None
            and packed.annotated.width * packed.annotated.height
            < layout.annotated.width * layout.annotated.height
        ):
            return packed
    return layout


# prepare one camera image request
def prepare_camera_request(
    image_bytes: bytes,
    detection_areas_header: str | None,
    camera_id_header: str | None,
) -> PreparedCameraImage:
    camera_id, areas, image = _read_camera_request(
        image_bytes, detection_areas_header, camera_id_header, review=False
    )
    combined_mask = _selection_mask(image, areas)
    fingerprint = _fingerprint(image, combined_mask, areas)
    layout = _prepare_layout(image, areas, combined_mask, review=False)
    image_base64 = _encode_png(
        layout.annotated,
        camera_id,
        layout.annotations,
        round(layout.rotation_degrees, 6),
        layout.sections,
    )
    return PreparedCameraImage(
        image_base64=image_base64,
        fingerprint=fingerprint,
        width=layout.annotated.width,
        height=layout.annotated.height,
        source_width=image.width,
        source_height=image.height,
        rotation_degrees=round(layout.rotation_degrees, 6),
        # stable lane order
        lane_ids=tuple(area.area_id for area in areas.allowed),
        sections=layout.sections,
    )


# reject review output beyond the bounded contour budget
def _review_complexity_error() -> CameraPreparationError:
    return CameraPreparationError("prepared review contours exceed their limit", 413)


# preserve hole winding and full-area boundaries
def _twice_ring_area(ring: list[Point]) -> int:
    return sum(
        x * ring[index - 1][1] - y * ring[index - 1][0]
        for index, (x, y) in enumerate(ring)
    )


# simplify long staircase runs without losing tiny components
def _simplify_review_ring(ring: list[Point]) -> list[Point]:
    # discard exact straight runs before choosing a closed-ring split
    corners = []
    for index, (x, y) in enumerate(ring):
        previous = ring[index - 1]
        following = ring[(index + 1) % len(ring)]
        # exclude intermediate vertices on axis-aligned pixel edges
        if not (previous[0] == x == following[0] or previous[1] == y == following[1]):
            corners.append((x, y))
    ring = corners
    area = _twice_ring_area(ring)
    # keep rectangles, tiny islands and tiny holes exact
    if len(ring) <= 4 or abs(area) <= 8:
        return ring
    # split the closed ring at a reproducible opposite vertex
    x0, y0 = ring[0]
    opposite = max(
        range(1, len(ring)),
        key=lambda index: (ring[index][0] - x0) ** 2 + (ring[index][1] - y0) ** 2,
    )
    points = [*ring, ring[0]]
    keep = {0, opposite}
    work = [(0, opposite), (opposite, len(ring))]
    remaining = len(ring) * 64
    # retain vertices only where the segment exceeds the native-pixel tolerance
    while work:
        start, end = work.pop()
        x0, y0 = points[start]
        x1, y1 = points[end]
        dx, dy = x1 - x0, y1 - y0
        length_squared = dx * dx + dy * dy
        furthest = start
        limit = _REVIEW_CONTOUR_TOLERANCE**2
        remaining -= end - start
        # bound worst-case repeated scans of intricate masks
        if remaining < 0:
            raise _review_complexity_error()
        # measure distance to the finite segment
        for index in range(start + 1, end):
            x, y = points[index]
            position = 0.0
            # clamp projection beyond either endpoint
            if length_squared:
                position = max(
                    0.0, min(1.0, ((x - x0) * dx + (y - y0) * dy) / length_squared)
                )
            distance = (x - x0 - position * dx) ** 2 + (y - y0 - position * dy) ** 2
            # record the largest deviation so far
            if distance > limit:
                limit, furthest = distance, index
        # split only segments that still need a vertex
        if furthest != start:
            keep.add(furthest)
            work.extend(((start, furthest), (furthest, end)))
    simplified = [ring[index] for index in sorted(keep)]
    # degenerate and winding-flipped simplifications retain their exact ring
    if len(simplified) < 3 or _twice_ring_area(simplified) * area <= 0:
        return ring
    return simplified


# trace every foreground cell boundary with its filled side on the right
def _lane_mask_contours(mask: Image.Image) -> list[list[Point]]:
    width, height = mask.size
    stride = width + 1
    pixels = mask.tobytes()
    directions = (1, stride, -1, -stride)
    outgoing: dict[int, int] = {}
    edge_count = 0

    # encode a directed edge at the exact pixel corner
    def add_edge(corner: int, direction: int) -> None:
        nonlocal edge_count
        edge_count += 1
        # stop before adversarial fragmentation becomes an oversized graph
        if edge_count > _MAX_REVIEW_CONTOUR_EDGES:
            raise _review_complexity_error()
        outgoing[corner] = outgoing.get(corner, 0) | (1 << direction)

    # visit sparse foreground runs within the bounded mask
    for y in range(height):
        row = y * width
        # run endpoints contribute vertical edges
        for match in _FOREGROUND_RUN.finditer(pixels, row, row + width):
            start, end = match.start() - row, match.end() - row
            corner = y * stride + start
            add_edge(corner + stride, 3)
            add_edge(corner + end - start, 1)
            # compare above and below the run to find horizontal edges
            for x in range(start, end):
                corner = y * stride + x
                # top boundary
                if not y or not pixels[row + x - width]:
                    add_edge(corner, 0)
                # bottom boundary
                if y == height - 1 or not pixels[row + x + width]:
                    add_edge(corner + stride + 1, 2)

    rings: list[list[Point]] = []
    vertex_count = 0
    # each unconsumed edge belongs to an exterior or hole ring
    while outgoing:
        corner = start = next(iter(outgoing))
        direction = (outgoing[start] & -outgoing[start]).bit_length() - 1
        ring: list[Point] = []
        # consume one edge at a time without diagonal cross-links
        while True:
            ring.append((corner % stride, corner // stride))
            outgoing[corner] ^= 1 << direction
            # remove exhausted vertices
            if not outgoing[corner]:
                del outgoing[corner]
            corner += directions[direction]
            # return before selecting any edge from another touching ring
            if corner == start:
                break
            choices = outgoing[corner]
            direction = next(
                turn
                for turn in ((direction + 1) % 4, direction, (direction - 1) % 4)
                if choices & (1 << turn)
            )
        ring = _simplify_review_ring(ring)
        vertex_count += len(ring)
        # preserve complete rings rather than truncating to available space
        if (
            len(rings) >= _MAX_REVIEW_CONTOUR_RINGS
            or vertex_count > _MAX_REVIEW_CONTOUR_VERTICES
        ):
            raise _review_complexity_error()
        rings.append(ring)
    return rings


# reconstruct clean display pixels only for a byte-identical archived frame
def prepare_camera_review(
    image_bytes: bytes,
    detection_areas_header: str | None,
    camera_id_header: str | None,
    expected_digest: str | None,
) -> dict[str, object]:
    # accept only the authoritative retained digest format
    if expected_digest is None or not _REVIEW_DIGEST.fullmatch(expected_digest):
        raise CameraPreparationError("X-Prepared-Sha256 must be a lowercase SHA-256")
    camera_id, areas, image = _read_camera_request(
        image_bytes, detection_areas_header, camera_id_header, review=True
    )
    layout = _prepare_layout(image, areas, _selection_mask(image, areas), review=True)
    rotation = round(layout.rotation_degrees, 6)
    annotated = _encode_png(
        layout.annotated, camera_id, layout.annotations, rotation, layout.sections
    )
    # do not deliver reconstructed pixels if canonical replay differs
    if hashlib.sha256(base64.b64decode(annotated)).hexdigest() != expected_digest:
        raise CameraPreparationError(
            "prepared replay does not match retained evidence", 409
        )
    panel = layout.review_panel
    assert panel is not None
    clean = layout.annotated.copy()
    clean.paste((0, 0, 0), (0, 0, panel.image.width + 2, panel.image.height + 2))
    clean.paste(panel.image, (1, 1))
    contours = []
    ring_count = vertex_count = 0
    # maintain lane order and map corners into the full padded png
    for area, mask in zip(areas.allowed, panel.lane_masks, strict=True):
        rings = _lane_mask_contours(mask)
        ring_count += len(rings)
        vertex_count += sum(len(ring) for ring in rings)
        # cap total geometry across all lanes
        if (
            ring_count > _MAX_REVIEW_CONTOUR_RINGS
            or vertex_count > _MAX_REVIEW_CONTOUR_VERTICES
        ):
            raise _review_complexity_error()
        contours.append(
            {
                "laneId": area.area_id,
                "contours": [[(x + 1, y + 1) for x, y in ring] for ring in rings],
            }
        )
    display = _encode_png(
        clean, camera_id, layout.annotations, rotation, layout.sections
    )
    # bound the encoded display before returning it to the owner gateway
    if len(base64.b64decode(display)) > _MAX_REVIEW_PNG_BYTES:
        raise CameraPreparationError("prepared review PNG exceeds its limit", 413)
    return {
        "sourceSha256": hashlib.sha256(image_bytes).hexdigest(),
        "preparedSha256": expected_digest,
        "imageBase64": display,
        "width": clean.width,
        "height": clean.height,
        "laneContours": contours,
    }
