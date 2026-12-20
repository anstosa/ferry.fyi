"""camera image preprocessing tests."""

from __future__ import annotations

import base64
import hashlib
import io
import json
import math

import pytest
from fastapi.testclient import TestClient
from PIL import Image, ImageChops, ImageDraw, ImageFilter

from app import camera_preprocessing
from app.camera_preprocessing import (
    MAX_IMAGE_BYTES,
    CameraPreparationError,
    prepare_camera_request,
)
from app.main import create_app


# non-loading provider spy
class ProviderSpy:
    # spy setup
    def __init__(self) -> None:
        self.ready_calls = 0
        self.detect_calls = 0

    # provider name
    @property
    def name(self) -> str:
        return "spy"

    # readiness spy
    def ready(self) -> None:
        self.ready_calls += 1

    # detection spy
    def detect(self, image: Image.Image) -> list:
        self.detect_calls += 1
        return []


# encode a synthetic image
def encode_png(image: Image.Image) -> bytes:
    buffer = io.BytesIO()
    image.save(buffer, format="PNG")
    return buffer.getvalue()


# create canonical request geometry
def area_header(
    *,
    label: str = "lane one",
    frame_size: tuple[int, int] | None = (20, 20),
    polygon: list[list[float]] | None = None,
    excluded: list[dict[str, object]] | None = None,
) -> str:
    # default polygon selection
    selected_polygon = (
        polygon
        if polygon is not None
        else [
            [0.2, 0.2],
            [0.8, 0.2],
            [0.8, 0.8],
            [0.2, 0.8],
        ]
    )
    # default exclusion selection
    selected_excluded = (
        excluded
        if excluded is not None
        else [
            {
                "id": "center-hole",
                "label": "center hole",
                "polygon": [
                    [0.45, 0.45],
                    [0.55, 0.45],
                    [0.55, 0.55],
                    [0.45, 0.55],
                ],
            }
        ]
    )
    payload: dict[str, object] = {
        "allowedAreas": [
            {
                "id": "camera_lane_1_front",
                "label": label,
                "polygon": selected_polygon,
            }
        ],
        "excludedAreas": selected_excluded,
    }
    # optional-frame branch
    if frame_size is not None:
        payload["frameSize"] = {"width": frame_size[0], "height": frame_size[1]}
    return json.dumps(payload)


# decode one preprocessing response image
def decode_prepared_image(image_base64: str) -> Image.Image:
    image = Image.open(io.BytesIO(base64.b64decode(image_base64)))
    image.load()
    return image


# canonical countable-pixel fingerprint behavior
def test_fingerprint_ignores_labels_and_non_countable_pixels() -> None:
    base = Image.new("RGB", (20, 20), color=(20, 30, 40))
    outside_changed = base.copy()
    outside_changed.putpixel((1, 1), (255, 0, 0))
    outside_changed.putpixel((10, 10), (0, 255, 0))

    first = prepare_camera_request(encode_png(base), area_header(), "camera-1")
    changed = prepare_camera_request(
        encode_png(outside_changed),
        area_header(label="renamed lane"),
        "camera-1",
    )

    assert first.fingerprint == changed.fingerprint
    assert first.image_base64 != changed.image_base64


# countable changes invalidate reuse
def test_fingerprint_changes_for_selected_lane_pixels() -> None:
    base = Image.new("RGB", (20, 20), color=(20, 30, 40))
    changed = base.copy()
    changed.putpixel((6, 6), (255, 0, 0))

    first = prepare_camera_request(encode_png(base), area_header(), "camera-1")
    second = prepare_camera_request(encode_png(changed), area_header(), "camera-1")

    assert first.fingerprint != second.fingerprint


# semantic geometry order stays fingerprint-stable
def test_fingerprint_canonicalizes_area_and_polygon_order() -> None:
    image = Image.new("RGB", (20, 20), color=(20, 30, 40))
    left = [[0.1, 0.1], [0.4, 0.1], [0.4, 0.9], [0.1, 0.9]]
    right = [[0.6, 0.1], [0.9, 0.1], [0.9, 0.9], [0.6, 0.9]]
    first_header = json.dumps(
        {
            "frameSize": {"width": 20, "height": 20},
            "allowedAreas": [
                {"id": "left", "label": "left", "polygon": left},
                {"id": "right", "label": "right", "polygon": right},
            ],
            "excludedAreas": [],
        }
    )
    second_header = json.dumps(
        {
            "frameSize": {"width": 20, "height": 20},
            "allowedAreas": [
                {
                    "id": "right",
                    "label": "renamed right",
                    "polygon": list(reversed(right[1:] + right[:1])),
                },
                {
                    "id": "left",
                    "label": "renamed left",
                    "polygon": left[2:] + left[:2],
                },
            ],
            "excludedAreas": [],
        }
    )

    first = prepare_camera_request(encode_png(image), first_header, "camera-1")
    second = prepare_camera_request(encode_png(image), second_header, "camera-1")

    assert first.fingerprint == second.fingerprint


# exclusion holes and outside pixels are blacked out
def test_prepared_png_masks_exclusions_and_preserves_identity_metadata() -> None:
    image = Image.new("RGB", (20, 20), color="white")

    prepared = prepare_camera_request(encode_png(image), area_header(), "camera-1")
    decoded = decode_prepared_image(prepared.image_base64)
    annotations = json.loads(decoded.info["laneAnnotations"])

    assert prepared.source_width == 20
    assert prepared.source_height == 20
    assert decoded.size == (prepared.width, prepared.height)
    assert decoded.info["cameraId"] == "camera-1"
    assert annotations[0]["laneId"] == "camera_lane_1_front"
    assert annotations[0]["marker"] == "1"
    assert annotations[0]["transformedBounds"] is not None
    # rendered color inventory
    colors = {
        color
        for _, color in decoded.getcolors(maxcolors=decoded.width * decoded.height)
    }
    assert (0, 0, 0) in colors
    assert (255, 255, 255) in colors


# diagonal lanes use a deterministic smaller native-scale rectangle
def test_diagonal_lane_rotates_to_smallest_bbox_without_downsampling() -> None:
    image = Image.new("RGB", (100, 100), color="white")
    diagonal = [
        [0.08, 0.12],
        [0.12, 0.08],
        [0.92, 0.88],
        [0.88, 0.92],
    ]
    header = area_header(frame_size=(100, 100), polygon=diagonal, excluded=[])

    first = prepare_camera_request(encode_png(image), header, "diagonal-camera")
    second = prepare_camera_request(encode_png(image), header, "diagonal-camera")

    assert first.rotation_degrees == second.rotation_degrees
    assert (first.width, first.height) == (second.width, second.height)
    assert abs(first.rotation_degrees) == pytest.approx(45.0)
    assert first.width * first.height < 85 * 85
    assert max(first.width, first.height) >= 112
    assert min(first.width, first.height) >= 5


# transformed lane landmarks retain scale and identity around an exclusion
def test_rotated_lane_landmarks_preserve_scale_bounds_and_masking() -> None:
    image = Image.new("RGB", (200, 160), color=(12, 18, 24))
    draw = ImageDraw.Draw(image)
    polygons = [
        [(20, 20), (180, 100), (174, 112), (14, 32)],
        [(20, 60), (180, 140), (174, 152), (14, 72)],
    ]
    landmarks = [
        [
            ((32, 34), (231, 37, 119)),
            ((96, 66), (32, 202, 173)),
            ((160, 98), (153, 91, 31)),
        ],
        [
            ((32, 74), (79, 113, 213)),
            ((96, 106), (217, 173, 53)),
            ((160, 138), (121, 51, 183)),
        ],
    ]
    # paint separate lane content and six distinct interior landmarks
    for polygon, lane_landmarks in zip(polygons, landmarks, strict=True):
        draw.polygon(polygon, fill="white")
        # keep each landmark large enough to retain an interpolation-safe core
        for (x, y), color in lane_landmarks:
            draw.rectangle((x - 4, y - 4, x + 4, y + 4), fill=color)
    excluded_color = (255, 0, 250)
    draw.rectangle((123, 77, 133, 87), fill=excluded_color)
    lane_ids = ["diagonal-front", "diagonal-back"]
    header = json.dumps(
        {
            "frameSize": {"width": 200, "height": 160},
            "allowedAreas": [
                {
                    "id": lane_id,
                    "label": lane_id,
                    "polygon": [[x / 200, y / 160] for x, y in polygon],
                }
                for lane_id, polygon in zip(lane_ids, polygons, strict=True)
            ],
            "excludedAreas": [
                {
                    "id": "excluded-gap",
                    "label": "excluded gap",
                    "polygon": [
                        [123 / 200, 77 / 160],
                        [133 / 200, 77 / 160],
                        [133 / 200, 87 / 160],
                        [123 / 200, 87 / 160],
                    ],
                }
            ],
        }
    )
    prepared = prepare_camera_request(encode_png(image), header, "diagonal-camera")
    decoded = decode_prepared_image(prepared.image_base64)
    annotations = json.loads(decoded.info["laneAnnotations"])
    assert any(
        1 < abs(section["rotationDegrees"]) < 89 for section in prepared.sections
    )
    assert prepared.lane_ids == tuple(lane_ids)
    assert excluded_color not in {
        color for _, color in decoded.getcolors(decoded.width * decoded.height)
    }
    # associate each visible landmark with its lane's public transformed bounds
    for index, (annotation, lane_landmarks) in enumerate(
        zip(annotations, landmarks, strict=True)
    ):
        assert annotation["laneId"] == lane_ids[index]
        assert annotation["marker"] == str(index + 1)
        left, top, right, bottom = annotation["transformedBounds"]
        assert 0 <= left < right <= decoded.width
        assert 0 <= top < bottom <= decoded.height
        centers = []
        # derive public-output landmark centers without production geometry helpers
        for _, color in lane_landmarks:
            pixels = [
                (x, y)
                for y in range(decoded.height)
                for x in range(decoded.width)
                if decoded.getpixel((x, y)) == color
            ]
            assert len(pixels) >= 8
            assert all(left <= x < right and top <= y < bottom for x, y in pixels)
            centers.append(
                (
                    sum(x for x, _ in pixels) / len(pixels),
                    sum(y for _, y in pixels) / len(pixels),
                )
            )
        # native distances remain unchanged within each independently moved fragment
        for section in prepared.sections:
            # another lane's source rectangle is not this lane's evidence
            if lane_ids[index] not in section["laneIds"]:
                continue
            source_left, source_top, source_right, source_bottom = section[
                "sourceBounds"
            ]
            selected = [
                position
                for position, ((x, y), _) in enumerate(lane_landmarks)
                if source_left <= x < source_right and source_top <= y < source_bottom
            ]
            # exclusion-separated landmarks intentionally no longer share a transform
            if len(selected) > 1:
                first, last = selected[0], selected[-1]
                assert math.dist(centers[first], centers[last]) == pytest.approx(
                    math.dist(lane_landmarks[first][0], lane_landmarks[last][0]),
                    abs=1.5,
                )


# dense sections retain visible unique identities without painting over target pixels
@pytest.mark.parametrize("nested", [False, True])
def test_dense_fourteen_section_crop_keeps_every_marker_visible(nested: bool) -> None:
    image = Image.new("RGB", (280, 48), color=(23, 29, 41))
    areas = []
    # cover the full crop, including cases with interior-only section boundaries
    for index in range(14):
        left = index / 14
        right = (index + 1) / 14
        top, bottom = 0.0, 1.0
        # leave interior masks at least two source pixels from the outer perimeter
        if nested:
            left = (index + 1) / 56 if index else 0.0
            right = 1 - left
            top = left
            bottom = right
        areas.append(
            {
                "id": f"lane-{index + 1}",
                "label": f"lane {index + 1}",
                "polygon": [[left, top], [right, top], [right, bottom], [left, bottom]],
            }
        )
    header = json.dumps({"allowedAreas": areas, "excludedAreas": []})
    prepared = prepare_camera_request(encode_png(image), header, "dense-camera")
    decoded = decode_prepared_image(prepared.image_base64)
    annotations = json.loads(decoded.info["laneAnnotations"])
    assert len(annotations) == 14
    assert len({tuple(annotation["colorRgb"]) for annotation in annotations}) == 14
    assert [annotation["laneId"] for annotation in annotations] == [
        area["id"] for area in areas
    ]
    bounds = [annotation["transformedBounds"] for annotation in annotations]
    panel_box = (
        min(bound[0] for bound in bounds),
        min(bound[1] for bound in bounds),
        max(bound[2] for bound in bounds),
        max(bound[3] for bound in bounds),
    )
    assert decoded.crop(panel_box).size == image.size
    panel = decoded.crop(panel_box)
    difference = ImageChops.difference(panel, image).convert("L").point(
        lambda value: 255 if value else 0
    )
    possible_boundaries = Image.new("L", image.size, color=0)
    # allow only one-pixel lane boundary ink inside countable pixels
    for area in areas:
        lane = Image.new("L", image.size, color=0)
        ImageDraw.Draw(lane).polygon(
            [
                (round(x * image.width), round(y * image.height))
                for x, y in area["polygon"]
            ],
            fill=255,
        )
        boundary = ImageChops.subtract(lane, lane.filter(ImageFilter.MinFilter(3)))
        possible_boundaries = ImageChops.lighter(possible_boundaries, boundary)
    assert difference.getbbox() is not None
    assert ImageChops.subtract(difference, possible_boundaries).getbbox() is None
    outline_colors = {
        tuple(annotation["colorRgb"]) for annotation in annotations
    }
    assert {
        panel.getpixel((x, y))
        for y in range(panel.height)
        for x in range(panel.width)
        if difference.getpixel((x, y))
    } <= outline_colors
    measure = ImageDraw.Draw(decoded)
    # verify actual numeric glyph ink outside the lane panel
    for index, annotation in enumerate(annotations):
        marker = str(index + 1)
        assert annotation["marker"] == marker
        assert annotation["markerPosition"] is not None
        x, y = annotation["markerPosition"]
        # bind each boundary segment to the same color as its numeric legend
        if not nested:
            left, top, right, _ = annotation["transformedBounds"]
            edge = decoded.crop((left, top - 1, right, top))
            edge_colors = {color for _, color in edge.getcolors(decoded.width)}
            assert tuple(annotation["colorRgb"]) in edge_colors
        glyph_box = measure.textbbox((x, y), marker)
        assert glyph_box[1] >= panel_box[3]
        assert glyph_box[2] <= decoded.width
        assert glyph_box[3] <= decoded.height
        colors = {color for _, color in decoded.crop(glyph_box).getcolors(1000)}
        ink = max(colors, key=sum)
        scale = max(ink) / max(annotation["colorRgb"])
        assert scale > 0.5
        assert ink == pytest.approx(
            tuple(channel * scale for channel in annotation["colorRgb"]), abs=1
        )
        expected_label = marker
        # interior sections must render their actual native bounds, not only an id
        if nested and index > 0:
            expected_label += (
                " ["
                + ",".join(str(value) for value in annotation["transformedBounds"])
                + "]"
            )
        label_box = measure.textbbox((x, y), expected_label)
        legend_box = annotation["legendBounds"]
        assert label_box[2] <= legend_box[2]
        assert label_box[3] <= legend_box[3]
        glyph_origin = measure.textbbox((0, 0), expected_label)
        expected_ink = Image.new(
            "RGB",
            (label_box[2] - label_box[0], label_box[3] - label_box[1]),
            color="black",
        )
        ImageDraw.Draw(expected_ink).text(
            (-glyph_origin[0], -glyph_origin[1]),
            expected_label,
            fill=tuple(annotation["colorRgb"]),
        )
        assert decoded.crop(label_box).tobytes() == expected_ink.tobytes()
    # the visible caption defines the positional legend contract
    if nested:
        band = decoded.crop(
            (0, panel_box[3] + 1, decoded.width, annotations[0]["legendBounds"][1])
        )
        caption_box = band.getbbox()
        assert caption_box is not None
        caption = "bounds [x0,y0,x1,y1]"
        origin = measure.textbbox((0, 0), caption)
        expected_caption = Image.new(
            "RGB", (origin[2] - origin[0], origin[3] - origin[1]), color="black"
        )
        ImageDraw.Draw(expected_caption).text(
            (-origin[0], -origin[1]), caption, fill="white"
        )
        expected_box = expected_caption.getbbox()
        assert expected_box is not None
        expected_caption = expected_caption.crop(expected_box)
        assert band.crop(caption_box).size == expected_caption.size
        assert band.crop(caption_box).tobytes() == expected_caption.tobytes()


# shared lane edges retain both configured outline colors
def test_adjacent_lane_boundary_draws_parallel_native_color_lines() -> None:
    image = Image.new("RGB", (40, 30), (23, 29, 41))
    polygons = [
        [(0, 0), (19, 0), (19, 29), (0, 29)],
        [(20, 0), (39, 0), (39, 29), (20, 29)],
    ]
    prepared = prepare_camera_request(
        encode_png(image), section_header(image.size, polygons), "shared-boundary"
    )
    decoded = decode_prepared_image(prepared.image_base64)
    annotations = json.loads(decoded.info["laneAnnotations"])
    first_bounds = annotations[0]["transformedBounds"]
    second_bounds = annotations[1]["transformedBounds"]
    top = max(first_bounds[1], second_bounds[1]) + 2
    bottom = min(first_bounds[3], second_bounds[3]) - 2

    assert {
        decoded.getpixel((first_bounds[2] - 1, y)) for y in range(top, bottom)
    } == {tuple(annotations[0]["colorRgb"])}
    assert {
        decoded.getpixel((second_bounds[0], y)) for y in range(top, bottom)
    } == {tuple(annotations[1]["colorRgb"])}


# coincident outlines alternate colors instead of hiding an earlier lane
@pytest.mark.parametrize("duplicate_count", [2, 3])
def test_duplicate_lane_boundaries_show_every_outline_color(
    duplicate_count: int,
) -> None:
    image = Image.new("RGB", (40, 30), (23, 29, 41))
    polygon = [(4, 4), (35, 4), (35, 25), (4, 25)]
    prepared = prepare_camera_request(
        encode_png(image),
        section_header(image.size, [polygon] * duplicate_count),
        "duplicate-boundary",
    )
    decoded = decode_prepared_image(prepared.image_base64)
    annotations = json.loads(decoded.info["laneAnnotations"])
    bounds = annotations[0]["transformedBounds"]
    panel = decoded.crop((0, 0, bounds[2] + 1, bounds[3] + 1))
    panel_colors = {
        color for _, color in panel.getcolors(panel.width * panel.height)
    }

    assert all(
        tuple(annotation["colorRgb"]) in panel_colors for annotation in annotations
    )
    interior = decoded.crop(
        (bounds[0] + 2, bounds[1] + 2, bounds[2] - 2, bounds[3] - 2)
    )
    expected_interior = Image.new("RGB", interior.size, (23, 29, 41))
    assert interior.tobytes() == expected_interior.tobytes()


# short late-index overlaps use local rather than global color slots
def test_short_coincident_boundary_keeps_both_high_index_colors() -> None:
    image = Image.new("RGB", (40, 40), (23, 29, 41))
    outer = [(0, 0), (39, 0), (39, 39), (0, 39)]
    tiny = [(19, 19), (20, 19), (19, 20)]
    prepared = prepare_camera_request(
        encode_png(image),
        section_header(image.size, ([outer] * 10) + [tiny, tiny]),
        "short-duplicate-boundary",
    )
    decoded = decode_prepared_image(prepared.image_base64)
    annotations = json.loads(decoded.info["laneAnnotations"])
    bounds = annotations[-1]["transformedBounds"]
    overlap_crop = decoded.crop(bounds)
    overlap_colors = {
        color
        for _, color in overlap_crop.getcolors(
            overlap_crop.width * overlap_crop.height
        )
    }

    assert tuple(annotations[-2]["colorRgb"]) in overlap_colors
    assert tuple(annotations[-1]["colorRgb"]) in overlap_colors


# an entirely excluded section cannot be assigned an invented visual identity
def test_fully_masked_section_rejects_ambiguous_preparation() -> None:
    image = Image.new("RGB", (40, 20), color="white")
    left = [[0, 0], [0.5, 0], [0.5, 1], [0, 1]]
    right = [[0.5, 0], [1, 0], [1, 1], [0.5, 1]]
    header = json.dumps(
        {
            "allowedAreas": [
                {"id": "left", "label": "left", "polygon": left},
                {"id": "right", "label": "right", "polygon": right},
            ],
            "excludedAreas": [{"polygon": left}],
        }
    )
    with pytest.raises(CameraPreparationError):
        prepare_camera_request(encode_png(image), header, "masked-section-camera")


# the endpoint never resolves or invokes inference
def test_prepare_endpoint_returns_contract_without_provider_calls() -> None:
    provider = ProviderSpy()
    client = TestClient(create_app(provider))
    image = Image.new("RGB", (20, 20), color="white")

    response = client.post(
        "/prepare",
        content=encode_png(image),
        headers={
            "X-Camera-Id": "camera-1",
            "X-Detection-Areas": area_header(),
        },
    )

    assert response.status_code == 200
    payload = response.json()
    assert set(payload) == {
        "imageBase64",
        "fingerprint",
        "width",
        "height",
        "sourceWidth",
        "sourceHeight",
        "rotationDegrees",
        "laneIds",
        "sections",
    }
    assert payload["laneIds"] == ["camera_lane_1_front"]
    assert payload["sourceWidth"] == 20
    assert payload["sourceHeight"] == 20
    assert not payload["imageBase64"].startswith("data:")
    assert len(payload["fingerprint"]) == 64
    assert provider.ready_calls == 0
    assert provider.detect_calls == 0


# build pixel-aligned disconnected regions without mutating repository annotations
def section_header(
    size: tuple[int, int],
    polygons: list[list[tuple[int, int]]],
    excluded: list[list[tuple[int, int]]] | None = None,
) -> str:
    width, height = size
    return json.dumps(
        {
            "frameSize": {"width": width, "height": height},
            "allowedAreas": [
                {
                    "id": f"lane-{index}",
                    "label": f"lane {index}",
                    "polygon": [[x / width, y / height] for x, y in polygon],
                }
                for index, polygon in enumerate(polygons)
            ],
            "excludedAreas": [
                {"polygon": [[x / width, y / height] for x, y in polygon]}
                for polygon in (excluded or [])
            ],
        }
    )


# separated rectangles lose empty space but retain every native source pixel
def test_disconnected_rectangles_pack_with_native_pixels_and_lane_identity() -> None:
    image = Image.new("RGB", (400, 300), "black")
    colors = [(31, 109, 137), (173, 47, 89)]
    polygons = [
        [(10, 10), (29, 10), (29, 69), (10, 69)],
        [(330, 220), (389, 220), (389, 239), (330, 239)],
    ]
    draw = ImageDraw.Draw(image)
    # assign distinct source evidence to each section
    for polygon, color in zip(polygons, colors, strict=True):
        draw.polygon(polygon, fill=color)
    header = section_header(image.size, polygons)
    first = prepare_camera_request(encode_png(image), header, "separate")
    second = prepare_camera_request(encode_png(image), header, "separate")
    decoded = decode_prepared_image(first.image_base64)
    assert first == second
    assert first.rotation_degrees == 0
    assert len(first.sections) == 2
    assert first.width * first.height < image.width * image.height / 10
    assert first.lane_ids == ("lane-0", "lane-1")
    assert json.loads(decoded.info["sections"]) == json.loads(
        json.dumps(first.sections)
    )
    assert decoded.info["layoutVersion"] == "independent-sections-v1"
    # quarter turns pack tall and wide native rectangles without resizing
    assert any(section["rotationDegrees"] == 90 for section in first.sections)
    for index, section in enumerate(first.sections):
        left, top, right, bottom = section["packedBounds"]
        tile = decoded.crop((left, top, right, bottom))
        assert sorted(tile.size) == [20, 60]
        assert tile.tobytes() == Image.new("RGB", tile.size, colors[index]).tobytes()
        assert section["laneIds"] == [f"lane-{index}"]
    one, two = [section["packedBounds"] for section in first.sections]
    assert (
        one[2] + 2 <= two[0]
        or two[2] + 2 <= one[0]
        or one[3] + 2 <= two[1]
        or two[3] + 2 <= one[1]
    )
    annotations = json.loads(decoded.info["laneAnnotations"])
    assert [annotation["marker"] for annotation in annotations] == ["1", "2"]
    # both component outlines remain visibly tied to their original lane colors
    for section, annotation in zip(first.sections, annotations, strict=True):
        left, top, right, bottom = section["packedBounds"]
        edge = decoded.crop((left - 1, top - 1, right + 1, bottom + 1))
        assert tuple(annotation["colorRgb"]) in {
            color for _, color in edge.getcolors(edge.width * edge.height)
        }


# differently sloped components rotate independently without changing landmark scale
def test_disconnected_slopes_have_independent_rotations_and_native_distances() -> None:
    image = Image.new("RGB", (600, 400), "black")
    polygons = [
        [(20, 20), (180, 100), (174, 112), (14, 32)],
        [(410, 350), (570, 190), (578, 198), (418, 358)],
    ]
    landmarks = [
        [((45, 40), (53, 137, 181)), ((145, 90), (181, 71, 113))],
        [((434, 334), (91, 167, 43)), ((554, 214), (199, 83, 29))],
    ]
    draw = ImageDraw.Draw(image)
    # large constant-color landmarks retain interpolation-safe native cores
    for polygon, markers in zip(polygons, landmarks, strict=True):
        draw.polygon(polygon, fill="white")
        for (x, y), color in markers:
            draw.rectangle((x - 3, y - 3, x + 3, y + 3), fill=color)
    prepared = prepare_camera_request(
        encode_png(image), section_header(image.size, polygons), "sloped"
    )
    decoded = decode_prepared_image(prepared.image_base64)
    assert len(prepared.sections) == 2
    assert len({section["rotationDegrees"] % 90 for section in prepared.sections}) == 2
    assert prepared.width * prepared.height < 600 * 400 / 8
    # compare pixel landmarks directly rather than trusting production transform helpers
    for section, markers in zip(prepared.sections, landmarks, strict=True):
        left, top, right, bottom = section["packedBounds"]
        centers = []
        for _, color in markers:
            pixels = [
                (x, y)
                for y in range(top, bottom)
                for x in range(left, right)
                if decoded.getpixel((x, y)) == color
            ]
            assert len(pixels) >= 12
            centers.append(
                (
                    sum(x for x, _ in pixels) / len(pixels),
                    sum(y for _, y in pixels) / len(pixels),
                )
            )
        assert math.dist(*centers) == pytest.approx(
            math.dist(markers[0][0], markers[1][0]), abs=1.5
        )


# an exclusion can split a lane without duplicating its response identity
def test_exclusion_split_packs_multiple_fragments_under_one_lane_marker() -> None:
    image = Image.new("RGB", (400, 80), (27, 81, 143))
    polygon = [(0, 10), (399, 10), (399, 29), (0, 29)]
    gap = [(20, 0), (379, 0), (379, 79), (20, 79)]
    prepared = prepare_camera_request(
        encode_png(image), section_header(image.size, [polygon], [gap]), "split"
    )
    decoded = decode_prepared_image(prepared.image_base64)
    assert len(prepared.sections) == 2
    assert prepared.lane_ids == ("lane-0",)
    assert all(section["laneIds"] == ["lane-0"] for section in prepared.sections)
    assert len(json.loads(decoded.info["laneAnnotations"])) == 1
    assert prepared.width * prepared.height < 400 * 20
    # all unexcluded pixels survive exact axis-aligned packing
    assert (
        sum(
            count
            for count, color in decoded.getcolors(decoded.width * decoded.height)
            if color == (27, 81, 143)
        )
        == 800
    )


# touching and overlapping polygons remain a single spatially faithful panel
@pytest.mark.parametrize(
    "second",
    [
        [(20, 20), (39, 20), (39, 39), (20, 39)],
        [(15, 15), (34, 15), (34, 34), (15, 34)],
    ],
)
def test_diagonal_touch_and_overlap_do_not_duplicate_source_regions(
    second: list[tuple[int, int]],
) -> None:
    image = Image.new("RGB", (80, 80), (21, 73, 117))
    first = [(0, 0), (19, 0), (19, 19), (0, 19)]
    prepared = prepare_camera_request(
        encode_png(image), section_header(image.size, [first, second]), "touching"
    )
    assert len(prepared.sections) == 1
    assert prepared.sections[0]["laneIds"] == ["lane-0", "lane-1"]


# tiny gaps are retained when packing gutters and legends would enlarge the result
def test_packing_falls_back_when_the_final_annotated_image_is_not_smaller() -> None:
    image = Image.new("RGB", (61, 30), (31, 67, 103))
    polygons = [
        [(0, 0), (29, 0), (29, 29), (0, 29)],
        [(31, 0), (60, 0), (60, 29), (31, 29)],
    ]
    prepared = prepare_camera_request(
        encode_png(image), section_header(image.size, polygons), "small-gap"
    )
    assert len(prepared.sections) == 1
    decoded = decode_prepared_image(prepared.image_base64)
    expected = Image.new("RGB", (30, 30), (31, 67, 103)).tobytes()
    assert decoded.crop((1, 1, 31, 31)).tobytes() == expected
    assert decoded.crop((32, 1, 62, 31)).tobytes() == expected


# size-sorted placement does not reorder configured numeric lane markers
def test_packed_lane_order_is_independent_from_source_and_packing_order() -> None:
    image = Image.new("RGB", (200, 100), "white")
    polygons = [
        [(0, 0), (9, 0), (9, 9), (0, 9)],
        [(150, 70), (199, 70), (199, 99), (150, 99)],
    ]
    header = json.loads(section_header(image.size, polygons))
    header["allowedAreas"].reverse()
    prepared = prepare_camera_request(
        encode_png(image), json.dumps(header), "lane-order"
    )
    decoded = decode_prepared_image(prepared.image_base64)
    annotations = json.loads(decoded.info["laneAnnotations"])
    assert len(prepared.sections) == 2
    assert prepared.lane_ids == ("lane-1", "lane-0")
    assert [section["laneIds"] for section in prepared.sections] == [
        ["lane-0"],
        ["lane-1"],
    ]
    assert [
        (annotation["laneId"], annotation["marker"]) for annotation in annotations
    ] == [("lane-1", "1"), ("lane-0", "2")]


# the preprocessing version invalidates classifications from old annotations
def test_outline_version_invalidates_previous_pixel_fingerprints(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    image = Image.new("RGB", (20, 20), "white")
    packed_version = prepare_camera_request(
        encode_png(image), area_header(), "versioned"
    )
    monkeypatch.setattr(
        camera_preprocessing,
        "_FINGERPRINT_VERSION",
        "ferry-fyi-camera-fingerprint-v2-packed",
    )
    previous_version = prepare_camera_request(
        encode_png(image), area_header(), "versioned"
    )
    assert packed_version.fingerprint != previous_version.fingerprint


# adversarial fragmentation retains the old bounded common-crop behavior
def test_fragmentation_limits_fall_back_without_changing_supported_geometry(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    image = Image.new("RGB", (100, 40), "white")
    polygons = [
        [(0, 0), (9, 0), (9, 9), (0, 9)],
        [(90, 30), (99, 30), (99, 39), (90, 39)],
    ]
    monkeypatch.setattr(camera_preprocessing, "_MAX_PACKED_SECTIONS", 1)
    prepared = prepare_camera_request(
        encode_png(image), section_header(image.size, polygons), "bounded"
    )
    assert len(prepared.sections) == 1
    monkeypatch.setattr(camera_preprocessing, "_MAX_PACKED_SECTIONS", 128)
    monkeypatch.setattr(camera_preprocessing, "_MAX_COMPONENT_RUNS", 1)
    limited = prepare_camera_request(
        encode_png(image), section_header(image.size, polygons), "bounded"
    )
    assert limited == prepared


# aggregate mask budgets stop optional work before lane inventories amplify memory
def test_packing_mask_budget_skips_fragment_preparation(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    image = Image.new("RGB", (100, 40), "white")
    polygons = [
        [(0, 0), (9, 0), (9, 9), (0, 9)],
        [(90, 30), (99, 30), (99, 39), (90, 39)],
    ]
    monkeypatch.setattr(camera_preprocessing, "_MAX_PACKING_MASK_PIXELS", 1)

    # crossing the inventory budget must not allocate any per-component masks
    def reject_fragments(*_args: object) -> None:
        pytest.fail("fragment preparation exceeded its aggregate budget")

    monkeypatch.setattr(
        camera_preprocessing, "_prepare_disconnected_sections", reject_fragments
    )
    prepared = prepare_camera_request(
        encode_png(image), section_header(image.size, polygons), "mask-budget"
    )
    assert len(prepared.sections) == 1


# interlocking component rectangles and packed masks each have separate work guards
def test_fragment_and_packed_canvas_budgets_precede_allocation(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    image = Image.new("RGB", (20, 20), "white")
    header = area_header()
    areas = camera_preprocessing.parse_camera_areas(header)
    mask = camera_preprocessing._render_area_mask(
        image.size, areas.allowed, areas.excluded
    )
    components = camera_preprocessing._connected_sections(mask)
    assert components is not None
    monkeypatch.setattr(camera_preprocessing, "_MAX_PACKING_MASK_PIXELS", 1)

    # neither limit failure may allocate a new native mask or image
    def reject_allocation(*_args: object, **_kwargs: object) -> None:
        pytest.fail("mask budget was checked after allocation")

    monkeypatch.setattr(Image, "new", reject_allocation)
    assert (
        camera_preprocessing._prepare_disconnected_sections(image, components, [mask])
        is None
    )
    monkeypatch.setattr(
        camera_preprocessing, "_section_layout", lambda _sections: ((20, 20), [])
    )
    assert camera_preprocessing._pack_sections([], areas.allowed) is None


# the fallback does not retain a full-source raster for every lane simultaneously
def test_common_crop_streams_lane_masks(monkeypatch: pytest.MonkeyPatch) -> None:
    image = Image.new("RGB", (20, 20), "white")
    annotate = camera_preprocessing._annotate_lanes
    inspected = []

    # inspect the production annotation boundary without replacing its pixel proof
    def inspect_lanes(image, mask, lane_masks, areas):
        inspected.append(not isinstance(lane_masks, (list, tuple)))
        return annotate(image, mask, lane_masks, areas)

    monkeypatch.setattr(camera_preprocessing, "_annotate_lanes", inspect_lanes)
    prepare_camera_request(encode_png(image), area_header(), "streamed")
    assert inspected == [True]


# invalid request cases fail before preprocessing
@pytest.mark.parametrize(
    ("camera_id", "header", "detail"),
    [
        (None, area_header(), "X-Camera-Id must be a non-empty string"),
        ("camera-1", None, "X-Detection-Areas header is required"),
        (
            "camera-1",
            json.dumps({"allowedAreas": [], "excludedAreas": []}),
            "at least one allowed area is required",
        ),
        (
            "camera-1",
            json.dumps(
                {
                    "allowedAreas": [
                        {
                            "id": "lane",
                            "label": "lane",
                            "polygon": [[-0.1, 0], [1, 0], [1, 1]],
                        }
                    ],
                    "excludedAreas": [],
                }
            ),
            "polygon points must be normalized between 0 and 1",
        ),
        (
            "camera-1",
            json.dumps(
                {
                    "allowedAreas": [
                        {
                            "id": "lane",
                            "label": "first",
                            "polygon": [[0, 0], [0.5, 0], [0.5, 0.5]],
                        },
                        {
                            "id": "lane",
                            "label": "duplicate",
                            "polygon": [[0.5, 0.5], [1, 0.5], [1, 1]],
                        },
                    ],
                    "excludedAreas": [],
                }
            ),
            "allowed area ids must be unique",
        ),
    ],
)
def test_prepare_rejects_invalid_headers(
    camera_id: str | None,
    header: str | None,
    detail: str,
) -> None:
    client = TestClient(create_app(ProviderSpy()))
    image = Image.new("RGB", (20, 20), color="white")
    headers = {}
    # optional-camera header
    if camera_id is not None:
        headers["X-Camera-Id"] = camera_id
    # optional-area header
    if header is not None:
        headers["X-Detection-Areas"] = header

    response = client.post("/prepare", content=encode_png(image), headers=headers)

    assert response.status_code == 400
    assert response.json() == {"detail": detail}


# stale source geometry is rejected explicitly
def test_prepare_rejects_frame_size_mismatch() -> None:
    client = TestClient(create_app(ProviderSpy()))
    image = Image.new("RGB", (20, 20), color="white")

    response = client.post(
        "/prepare",
        content=encode_png(image),
        headers={
            "X-Camera-Id": "camera-1",
            "X-Detection-Areas": area_header(frame_size=(21, 20)),
        },
    )

    assert response.status_code == 400
    assert (
        "frameSize does not match decoded image dimensions" in response.json()["detail"]
    )


# oversized encoded inputs stop before image decoding
def test_prepare_rejects_oversized_body() -> None:
    with pytest.raises(CameraPreparationError) as error_info:
        prepare_camera_request(
            b"x" * (MAX_IMAGE_BYTES + 1),
            area_header(),
            "camera-1",
        )

    assert error_info.value.status_code == 413
    assert error_info.value.detail == "request image exceeds the 10 MiB limit"


# exclusions may remove the complete selected mask
def test_prepare_rejects_empty_effective_mask() -> None:
    image = Image.new("RGB", (20, 20), color="white")
    full_exclusion = [
        {
            "id": "all",
            "label": "all",
            "polygon": [[0, 0], [1, 0], [1, 1], [0, 1]],
        }
    ]

    with pytest.raises(
        CameraPreparationError, match="allowed areas select no source pixels"
    ):
        prepare_camera_request(
            encode_png(image),
            area_header(excluded=full_exclusion),
            "camera-1",
        )


# keep all complete mask boundaries including holes and single pixels
def test_review_contours_preserve_holes_and_tiny_islands() -> None:
    mask = Image.new("L", (18, 18), 0)
    draw = ImageDraw.Draw(mask)
    draw.rectangle((2, 2, 13, 13), fill=255)
    draw.rectangle((4, 5, 9, 11), fill=0)
    draw.point((15, 15), fill=255)
    draw.point((16, 16), fill=255)

    rings = camera_preprocessing._lane_mask_contours(mask)
    assert len(rings) == 4
    assert {len(ring) for ring in rings} == {4}
    assert {tuple(sorted(ring)) for ring in rings} == {
        ((2, 2), (2, 14), (14, 2), (14, 14)),
        ((4, 5), (4, 12), (10, 5), (10, 12)),
        ((15, 15), (15, 16), (16, 15), (16, 16)),
        ((16, 16), (16, 17), (17, 16), (17, 17)),
    }


# smooth a long diagonal without retaining its native staircase
def test_review_contour_simplifies_a_diagonal_band() -> None:
    mask = Image.new("L", (160, 160), 0)
    ImageDraw.Draw(mask).polygon([(10, 10), (130, 130), (140, 130), (20, 10)], fill=255)

    rings = camera_preprocessing._lane_mask_contours(mask)

    assert len(rings) == 1
    assert len(rings[0]) == 4
    assert any(
        abs(x - next_x) >= 119 and abs(y - next_y) >= 119
        for ((x, y), (next_x, next_y)) in zip(
            rings[0], [*rings[0][1:], rings[0][0]], strict=True
        )
    )


# restore covered road pixels and preserve legend without changing inference png
def test_review_replay_restores_clean_rgb_and_checks_exact_digest(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv("ENABLE_CAMERA_PREPARE_REVIEW", "1")
    provider = ProviderSpy()
    client = TestClient(create_app(provider))
    image = Image.new("RGB", (48, 32), (31, 81, 117))
    source = encode_png(image)
    header = section_header(
        image.size,
        [
            [(3, 5), (29, 5), (29, 26), (3, 26)],
            [(16, 5), (43, 5), (43, 26), (16, 26)],
        ],
    )
    headers = {"X-Camera-Id": "camera", "X-Detection-Areas": header}
    ordinary = client.post("/prepare", content=source, headers=headers)
    assert ordinary.status_code == 200
    exact_png = base64.b64decode(ordinary.json()["imageBase64"])
    prepared_sha256 = hashlib.sha256(exact_png).hexdigest()
    headers["X-Prepared-Sha256"] = prepared_sha256

    response = client.post("/prepare-review", content=source, headers=headers)

    assert response.status_code == 200
    assert response.headers["cache-control"] == "no-store"
    replay = response.json()
    assert set(replay) == {
        "sourceSha256",
        "preparedSha256",
        "imageBase64",
        "width",
        "height",
        "laneContours",
    }
    assert replay["sourceSha256"] == hashlib.sha256(source).hexdigest()
    assert replay["preparedSha256"] == prepared_sha256
    before = Image.open(io.BytesIO(exact_png))
    clean = decode_prepared_image(replay["imageBase64"])
    assert clean.size == before.size == (replay["width"], replay["height"])
    _, _, _, bottom = ordinary.json()["sections"][0]["packedBounds"]
    # legend rows stay byte-for-byte equal as decoded pixels
    legend = (0, bottom + 1, clean.width, clean.height)
    assert clean.crop(legend).tobytes() == before.crop(legend).tobytes()
    panel = (0, 0, clean.width, bottom)
    assert {color for _, color in clean.crop(panel).getcolors()} == {
        (0, 0, 0),
        (31, 81, 117),
    }
    assert ImageChops.difference(before.crop(panel), clean.crop(panel)).getbbox()
    # interior ink must restore the road instead of leaving a black scar
    assert any(
        restored == (31, 81, 117) and ink != restored
        for ink, restored in zip(
            before.get_flattened_data(), clean.get_flattened_data(), strict=True
        )
    )
    assert [entry["laneId"] for entry in replay["laneContours"]] == ["lane-0", "lane-1"]
    assert [len(entry["contours"]) for entry in replay["laneContours"]] == [1, 1]
    assert all(len(entry["contours"][0]) == 4 for entry in replay["laneContours"])
    assert (
        client.post("/prepare", content=source, headers=headers).json()
        == ordinary.json()
    )
    headers["X-Prepared-Sha256"] = "0" * 64
    assert (
        client.post("/prepare-review", content=source, headers=headers).status_code
        == 409
    )
    headers["X-Prepared-Sha256"] = "malformed"
    assert (
        client.post("/prepare-review", content=source, headers=headers).status_code
        == 400
    )
    assert provider.ready_calls == 0
    assert provider.detect_calls == 0


# match mask outlines to the canonical packed geometry even after a quarter turn
def test_review_replays_quarter_turned_sections() -> None:
    image = Image.new("RGB", (400, 300), color=(31, 81, 117))
    header = section_header(
        image.size,
        [
            [(10, 10), (29, 10), (29, 69), (10, 69)],
            [(330, 220), (389, 220), (389, 239), (330, 239)],
        ],
    )
    source = encode_png(image)
    retained = prepare_camera_request(source, header, "packed")
    digest = hashlib.sha256(base64.b64decode(retained.image_base64)).hexdigest()
    assert len(retained.sections) == 2
    assert any(section["rotationDegrees"] == 90 for section in retained.sections)

    replay = camera_preprocessing.prepare_camera_review(
        source, header, "packed", digest
    )

    for expected, entry in zip(retained.sections, replay["laneContours"], strict=True):
        x0, y0, x1, y1 = expected["packedBounds"]
        assert [entry["laneId"]] == expected["laneIds"]
        assert len(entry["contours"]) == 1
        assert set(entry["contours"][0]) == {(x0, y0), (x1, y0), (x1, y1), (x0, y1)}


# keep detector replay disabled by default
def test_review_replay_requires_explicit_enable(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.delenv("ENABLE_CAMERA_PREPARE_REVIEW", raising=False)
    client = TestClient(create_app(ProviderSpy()))

    assert client.post("/prepare-review", content=b"disabled").status_code == 404


# reject excessive replay body and geometry before expensive processing
def test_review_replay_stops_at_its_resource_limits(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setenv("ENABLE_CAMERA_PREPARE_REVIEW", "1")
    monkeypatch.setattr(camera_preprocessing, "_MAX_REVIEW_MASK_PIXELS", 399)
    source = encode_png(Image.new("RGB", (20, 20), "white"))
    headers = {
        "X-Camera-Id": "camera",
        "X-Detection-Areas": area_header(),
        "X-Prepared-Sha256": "0" * 64,
    }
    client = TestClient(create_app(ProviderSpy()))
    assert (
        client.post("/prepare-review", content=source, headers=headers).status_code
        == 413
    )
    assert client.post("/prepare", content=source, headers=headers).status_code == 200

    monkeypatch.setattr("app.main.MAX_IMAGE_BYTES", len(source) - 1)
    response = client.post("/prepare-review", content=source, headers=headers)
    assert response.status_code == 413
    assert response.json()["detail"] == "request image exceeds the 10 MiB limit"
