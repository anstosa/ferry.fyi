//! Compare the Rust camera source envelope with the exact current TypeScript branch.

// the standalone oracle mounts complete production admission modules
#![allow(dead_code)]
// snapshot admission owns a private scalar module while this source uses its public sibling
#![allow(clippy::duplicate_mod)]
#![forbid(unsafe_code)]

#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;
mod document_cache;
mod protocol;
mod query_policy;
mod route_match;
mod snapshot_camera_frames_projection;
mod snapshot_camera_frames_source;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_scalars;

use contract::{CameraFrameStatus, CameraFrameStatusEnvelope};
use snapshot_camera_frames_projection::CameraFramesProjectionInput;
use snapshot_camera_frames_source::{camera_frames_source_json, project_camera_frames_source};
use snapshot_json::{SnapshotJsonError, validate_render_input_json};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    io::{self, BufRead},
};

#[cfg(test)]
#[path = "snapshot_camera_frames_source_tests.rs"]
mod tests;

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;
const MAX_SECONDS: f64 = 8_640_000_000_000.0;
const CAMERA_RENDER_INPUT: &str = include_str!("camera_frames_snapshot_json_fixture.json");

/// Construct one generated private camera row.
fn frame(id: &str, error: Option<&str>) -> CameraFrameStatus {
    CameraFrameStatus {
        camera_id: id.to_owned(),
        checked_at: 1_775_000_000.0,
        error: error.map(str::to_owned),
        frame_token: None,
        frame_updated_at: None,
        image_url: format!("https://ferry.fyi/{id}.jpg"),
        is_stale: false,
    }
}

/// Build one closed fixture and its data-adapter insertion order.
fn fixture(name: &str) -> Result<(CameraFrameStatusEnvelope, Vec<String>), &'static str> {
    let mut rows = Vec::new();
    let source_updated_at = match name {
        "normal" => {
            rows.push(("available".to_owned(), frame("available", None)));
            rows.push((
                "unavailable".to_owned(),
                frame("unavailable", Some("private failure")),
            ));
            Some(1_774_999_999.0)
        }
        "empty" => None,
        "empty-finite" => Some(1.2345),
        "negative-sub-ms" => Some(-0.0009),
        "negative-fraction" => Some(-0.0019),
        "positive-fraction" => Some(0.0019),
        "near-second" => Some(0.99999),
        "max-date" => Some(MAX_SECONDS),
        "min-date" => Some(-MAX_SECONDS),
        "above-max-date" => Some(MAX_SECONDS + 1.0),
        "below-min-date" => Some(-MAX_SECONDS - 1.0),
        "nonfinite" => Some(f64::INFINITY),
        "forbidden-key" => {
            rows.push(("error".to_owned(), frame("public-id", None)));
            None
        }
        "ordering-unicode" => {
            // retain the raw adapter order before generated BTreeMap storage
            for key in ["tail", "10", "2", "雪"] {
                rows.push((key.to_owned(), frame(key, None)));
            }
            None
        }
        _ => return Err("unknown fixture"),
    };
    let order = rows.iter().map(|(key, _)| key.clone()).collect();
    Ok((
        CameraFrameStatusEnvelope {
            frames: BTreeMap::from_iter(rows),
            source_updated_at,
        },
        order,
    ))
}

/// Replace only the camera source inside the complete existing render fixture.
fn replace_camera_source(source_json: &[u8]) -> Result<Vec<u8>, &'static str> {
    const START: &str = r#""cameraFrames":"#;
    const END: &str = r#","notices":"#;
    let start = CAMERA_RENDER_INPUT.find(START).ok_or("camera source")? + START.len();
    let tail = &CAMERA_RENDER_INPUT[start..];
    let end = start + tail.find(END).ok_or("notices source")?;
    let mut input = Vec::with_capacity(CAMERA_RENDER_INPUT.len() + source_json.len());
    input.extend_from_slice(&CAMERA_RENDER_INPUT.as_bytes()[..start]);
    input.extend_from_slice(source_json);
    input.extend_from_slice(&CAMERA_RENDER_INPUT.as_bytes()[end..]);
    Ok(input)
}

/// Observe one source through projection and the real full-snapshot admission scanner.
fn observe(name: &str) -> Result<String, &'static str> {
    let (envelope, order) = fixture(name)?;
    let ordered_frame_ids = order.iter().map(String::as_str).collect::<Vec<_>>();
    let source = project_camera_frames_source(
        CameraFramesProjectionInput {
            envelope: &envelope,
            ordered_frame_ids: &ordered_frame_ids,
        },
        OBSERVED_MILLIS,
    );
    // nonfinite payload input is rejected before source serialization
    let Ok(source) = source else {
        return Ok("rejected".to_owned());
    };
    let json = camera_frames_source_json(&source).map_err(|_| "source serialization")?;
    let input = replace_camera_source(&json)?;
    // the existing higher admission remains the forbidden-key authority
    match validate_render_input_json("camera-source:oracle", &input) {
        Ok(_) => Ok(hex(&json)),
        Err(SnapshotJsonError::ForbiddenField) => Ok("rejected".to_owned()),
        Err(_) => Err("full snapshot admission"),
    }
}

/// Encode exact source bytes for line-oriented comparison.
fn hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    // write every byte without locale or Unicode normalization
    for byte in bytes {
        write!(&mut output, "{byte:02x}").expect("string write");
    }
    output
}

/// Read closed fixture names and emit actual source-envelope observations.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // preserve input order for deterministic diff diagnostics
    for line in io::stdin().lock().lines() {
        let name = line?;
        println!("{name}\t{}", observe(&name)?);
    }
    Ok(())
}
