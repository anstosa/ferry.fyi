//! Compare camera-frame projection with the exact current TypeScript closure and validator.

// the standalone oracle mounts full production contract and schema modules
#![allow(dead_code)]
#![forbid(unsafe_code)]

#[allow(unused_imports)]
#[path = "../contract/mod.rs"]
mod contract;
mod snapshot_camera_frames_projection;
mod snapshot_scalars;

use contract::{CameraFrameStatus, CameraFrameStatusEnvelope};
use snapshot_camera_frames_projection::*;
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    io::{self, BufRead},
};

include!("snapshot_schema_projection.rs");

#[cfg(test)]
#[path = "snapshot_camera_frames_projection_tests.rs"]
mod tests;

/// Construct one generated private frame row.
fn frame(
    camera_id: &str,
    error: Option<&str>,
    frame_token: Option<&str>,
    frame_updated_at: Option<f64>,
) -> CameraFrameStatus {
    CameraFrameStatus {
        camera_id: camera_id.to_owned(),
        checked_at: 1_775_000_000.0,
        error: error.map(str::to_owned),
        frame_token: frame_token.map(str::to_owned),
        frame_updated_at,
        image_url: format!("https://ferry.fyi/{camera_id}.jpg"),
        is_stale: false,
    }
}

/// Build one closed oracle case and its raw adapter insertion order.
fn fixture(name: &str) -> Result<(CameraFrameStatusEnvelope, Vec<String>), &'static str> {
    let mut rows = Vec::new();
    let source_updated_at = match name {
        "normal" => {
            rows.push((
                "available".to_owned(),
                frame("available", None, Some("token"), Some(1_774_999_999.0)),
            ));
            rows.push((
                "unavailable".to_owned(),
                frame("unavailable", Some("private failure"), None, None),
            ));
            Some(1_774_999_999.0)
        }
        "empty-error-unicode" => {
            let mut value = frame("cam-雪", Some(""), Some(""), None);
            value.image_url = "https://ferry.fyi/雪\"camera.jpg".to_owned();
            value.is_stale = true;
            rows.push(("cam-雪".to_owned(), value));
            None
        }
        "ordering" => {
            for key in [
                "tail",
                "10",
                "2",
                "01",
                "4294967294",
                "0",
                "4294967295",
                "雪",
            ] {
                rows.push((key.to_owned(), frame(key, None, None, None)));
            }
            Some(1.0)
        }
        "empty" => None,
        "nonfinite" => {
            let mut value = frame("invalid", None, None, Some(f64::INFINITY));
            value.checked_at = f64::NAN;
            rows.push(("invalid".to_owned(), value));
            Some(f64::NEG_INFINITY)
        }
        "private-key" => {
            rows.push(("error".to_owned(), frame("error-key", None, None, None)));
            None
        }
        "proto-key" => {
            rows.push(("__proto__".to_owned(), frame("proto", None, None, None)));
            None
        }
        "negative-zero" => {
            let mut value = frame("zero", None, Some(""), Some(-0.0));
            value.checked_at = -0.0;
            rows.push(("zero".to_owned(), value));
            Some(-0.0)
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

/// Hold one combined projector, validator and forbidden-boundary observation.
struct Observation {
    valid: bool,
    forbidden: bool,
    payload: String,
}

/// Observe one fixture through its raw data-adapter order.
fn observe_fixture(name: &str) -> Result<Observation, &'static str> {
    let (envelope, order) = fixture(name)?;
    let forbidden = order
        .iter()
        .any(|key| PUBLIC_SSR_FORBIDDEN_KEYS.contains(&key.as_str()));
    let ordered_frame_ids = order.iter().map(String::as_str).collect::<Vec<_>>();
    let projection = project_camera_frames(CameraFramesProjectionInput {
        envelope: &envelope,
        ordered_frame_ids: &ordered_frame_ids,
    });
    // nonfinite input is the only fixture expected to fail public admission
    if matches!(
        &projection,
        Err(CameraFramesProjectionError::NonFiniteNumber)
    ) {
        return Ok(Observation {
            valid: false,
            forbidden,
            payload: "rejected".to_owned(),
        });
    }
    let projected = projection.map_err(|_| "projection failed")?;
    let valid = camera_frames_validator(&projected);
    let payload = if valid && !forbidden {
        hex(&projected_camera_frames_json(&projected).map_err(|_| "JSON failed")?)
    } else {
        "rejected".to_owned()
    };
    Ok(Observation {
        valid,
        forbidden,
        payload,
    })
}

/// Match the extracted camera-frame field validator before JSON serialization.
fn camera_frames_validator(projected: &ProjectedCameraFrames) -> bool {
    projected
        .envelope()
        .source_updated_at
        .is_none_or(f64::is_finite)
        && projected.envelope().frames.values().all(|frame| {
            frame.checked_at.is_finite() && frame.frame_updated_at.is_none_or(f64::is_finite)
        })
}

/// Encode exact projected bytes for line-oriented oracle comparison.
fn hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    // write every byte without locale or Unicode normalization
    for byte in bytes {
        write!(&mut output, "{byte:02x}").expect("string write");
    }
    output
}

/// Read closed fixture names and emit validation, boundary and byte observations.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // preserve input order for deterministic diff diagnostics
    for line in io::stdin().lock().lines() {
        let name = line?;
        let observation = observe_fixture(&name)?;
        println!(
            "{name}\t{}\t{}\t{}",
            observation.valid, observation.forbidden, observation.payload
        );
    }
    Ok(())
}
